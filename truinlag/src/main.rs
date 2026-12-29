pub(crate) mod challenge;
pub(crate) mod engine;
mod error;
pub(crate) mod runtime;
pub(crate) mod session;
pub(crate) mod team;

use bonsaidb::{
    core::schema::{Collection, Schema, SerializedCollection},
    local::Database,
};
use challenge::{ChallengeEntry, ChallengeSetEntry, InOpenChallenge};
use chrono::Timelike;
use error::Result;
use libtruinlag::{commands::EngineAction, *};
use log::error;
use runtime::{InternEngineCommand, RuntimeRequest, manager};
use serde::{Deserialize, Serialize};
use session::Session;
use std::{any::type_name, collections::HashMap, ops::Range};
use team::{PeriodContext, TeamEntry};

/// this just starts the manager from the runtime :)
#[tokio::main]
async fn main() -> Result<()> {
    pretty_env_logger::init();
    manager().await.unwrap();
    Ok(())
}

/// This is to keep track of timers. A `TimerHook` represents a timer that should be currently
/// running. This is useful to cancel the timer if it is no longer needed or to restart it if it is
/// not actually running.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct TimerHook {
    pub payload: InternEngineCommand,
    pub end_time: chrono::DateTime<chrono::Local>,
    pub id: u64,
}

// This implementation exists for db backwards compatibility.
impl Default for TimerHook {
    fn default() -> Self {
        Self {
            payload: InternEngineCommand::Command(Box::new(EngineAction::Ping(None))),
            end_time: chrono::Local::now(),
            id: u64::MAX,
        }
    }
}

impl TimerHook {
    /// Returns a `RuntimeRequest` that cancels the timer.
    fn cancel_request(&self) -> RuntimeRequest {
        RuntimeRequest::CancelTimer(self.id)
    }

    /// Returns a `RuntimeRequest` that starts the timer.
    ///
    /// If an id is provided, it will overwrite the `TimerHook`'s current id.
    fn create_request(&self) -> RuntimeRequest {
        RuntimeRequest::CreateAlarm {
            time: self.end_time,
            payload: self.payload.clone(),
            id: self.id,
        }
    }
}

/// The `TimerTracker` is used to create new timers.
///
/// Each timer needs to have a unique id for it to be able to be cancelled. This struct contains
/// a simple counter that is incremented whenever a timer is created using it.
#[derive(Debug)]
pub struct TimerTracker {
    current_id: u64,
}

impl TimerTracker {
    /// Creates a new `TimerTracker`.
    fn new() -> Self {
        TimerTracker { current_id: 0 }
    }

    /// Returns a `RuntimeRequest` that creates a new alarm and a `TimerHook` that represents it.
    ///
    /// An alarm in truinlag is a request to the runtime to send an `InternEngineCommand` to the
    /// engine at a specific time. This method is used to create such alarms.
    fn alarm(
        &mut self,
        time: chrono::DateTime<chrono::Local>,
        payload: InternEngineCommand,
    ) -> (RuntimeRequest, TimerHook) {
        self.current_id = self.current_id.wrapping_add(1);
        (
            RuntimeRequest::CreateAlarm {
                time,
                payload: payload.clone(),
                id: self.current_id,
            },
            TimerHook {
                payload,
                end_time: time,
                id: self.current_id,
            },
        )
    }

    /// Returns a `RuntimeRequest` that creates a new timer and a `TimerHook` that represents it.
    ///
    /// A timer in truinlag is a request to the runtime to send an `InternEngineCommand` to the
    /// engine at a specific time. This method is used to create such timers.
    fn timer(
        &mut self,
        duration: chrono::TimeDelta,
        payload: InternEngineCommand,
    ) -> (RuntimeRequest, TimerHook) {
        let time = chrono::Local::now() + duration;
        self.alarm(time, payload)
    }
}

/// A grouping of references to data contained within the engine. Its primary purpose is to make
/// function signatures smaller.
#[derive(Debug)]
pub struct EngineContext<'a> {
    player_db: &'a mut DBMirror<PlayerEntry>,
    challenge_db: &'a DBMirror<ChallengeEntry>,
    challenge_set_db: &'a DBMirror<ChallengeSetEntry>,
    zone_db: &'a DBMirror<ZoneEntry>,
    past_game_db: &'a mut DBMirror<PastGameEntry>,
    picture_db: &'a mut DBMirror<PictureEntry>,
    timer_tracker: &'a mut TimerTracker,
    sector_db: &'a DBMirror<SectorEntry>,
}

/// A grouping of data contained within the relevant session and the engine. Its primary purpose is
/// to make function signatures smaller.
#[derive(Debug)]
pub struct SessionContext<'a> {
    engine_context: EngineContext<'a>,
    top_team_points: Option<u64>,
    session_id: u64,
    config: Config,
}

/// An owned copy of an entry in the database.
#[derive(Clone, Debug)]
pub struct ClonedDBEntry<T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    pub id: u64,
    pub contents: T,
}

impl<T> ClonedDBEntry<T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    /// Creates a `DBEntry` representation of the `ClonedDBEntry`
    pub fn as_borrowed(&self) -> DBEntry<'_, T> {
        DBEntry {
            id: self.id,
            contents: &self.contents,
        }
    }
}

/// An entry in the database.
#[derive(Debug, Clone, Copy)]
pub struct DBEntry<'a, T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    pub id: u64,
    pub contents: &'a T,
}

impl<T> DBEntry<'_, T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    /// Creates an owned copy of the database entry.
    pub fn clone_contents(&self) -> ClonedDBEntry<T> {
        ClonedDBEntry {
            id: self.id,
            contents: self.contents.clone(),
        }
    }
}

/// A mutable entry in the database.
#[derive(Debug)]
pub struct MutDBEntry<'a, T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    pub id: u64,
    pub contents: &'a mut T,
}

impl<T> MutDBEntry<'_, T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    /// Creates an owned copy of the database entry.
    pub fn clone_contents(&self) -> ClonedDBEntry<T> {
        ClonedDBEntry {
            id: self.id,
            contents: self.contents.clone(),
        }
    }
}

/// Used to remember changes in the db mirrors for less expensive autosaves and to enable
/// deletions.
#[derive(Clone, Debug)]
enum DBStatus {
    Unchanged,
    Edited,
    ToBeDeleted,
    BeingDeleted,
}

/// A mirror of a database collection that contains all entries (in memory!).
///
/// The truinlag engine needs to run strictly synchronously and its primary purpose is to
/// manipulate game data. If the data was stored in the database, the access would take a very long
/// time and the engine would be very slow. Since simple information about the game (like player
/// names and teams and point counts etc.) is very small, it's all stored in memory for much
/// quicker access and periodically written to disk in a separate task. The `DBMirror` struct
/// exists to facilitate this.
///
/// The `DBMirror` contains all database items and their status. Database items can be retreived
/// from the mirror and if an item is retreived mutably, its status is set to `Edited`. The autosave
/// will then extract all changes from the mirror, which yields all changed entries and sets their
/// status back to `Unchanged`. Items can also be deleted from the db. Deleted items are retained,
/// but have their status changed to `ToBeDeleted`. When the autosave extracts all changes, their
/// status is further changed to `BeingDeleted`. This is to prevent a desync between the database
/// and the mirror, which could occur of there was an error while deleting the file from the db.
/// The deleted entries are only deleted from the mirror once confirmation is received.
#[derive(Clone, Debug)]
pub struct DBMirror<T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    entries: Vec<Option<(T, DBStatus)>>,
}

impl<T> DBMirror<T>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64>,
    T: Clone,
{
    /// Loads a collection's contents from the db and creates a mirror.
    fn from_db(db: &Database) -> Self {
        let db_entries = T::all(db).query().unwrap();
        let max_id = db_entries.iter().fold(
            0,
            |acc, e| if e.header.id > acc { e.header.id } else { acc },
        ) as usize;
        let mut entries = vec![None; max_id + 1];
        for entry in db_entries {
            entries[entry.header.id as usize] = Some((entry.contents, DBStatus::Unchanged));
        }

        Self { entries }
    }

    /// Returns the amount of entries in the db
    fn count(&self) -> usize {
        self.entries.len()
    }

    /// Gets the item with the requested id from the db. Returns `None` if the item doesn't exist.
    fn get(&self, id: u64) -> Result<DBEntry<'_, T>, commands::Error> {
        match self.entries.get(id as usize) {
            // could be optimised with binary search?
            Some(Some((contents, status))) => match status {
                DBStatus::Unchanged | DBStatus::Edited => Ok(DBEntry { id, contents }),
                DBStatus::ToBeDeleted | DBStatus::BeingDeleted => Err(commands::Error::NotFound(
                    format!("{} with id {}", std::any::type_name::<T>(), id),
                )),
            },
            Some(None) | None => Err(commands::Error::NotFound(format!(
                "{} with id {}",
                std::any::type_name::<T>(),
                id
            ))),
        }
    }

    /// Mutably gets the item with the requested id from the db. Returns `None` if the item doesn't exist.
    fn get_mut(&mut self, id: u64) -> Result<MutDBEntry<'_, T>, commands::Error> {
        match self.entries.get_mut(id as usize) {
            Some(Some((contents, status))) => match status {
                DBStatus::Unchanged | DBStatus::Edited => {
                    *status = DBStatus::Edited;
                    Ok(MutDBEntry { id, contents })
                }
                DBStatus::ToBeDeleted | DBStatus::BeingDeleted => Err(commands::Error::NotFound(
                    format!("{} with id {}", std::any::type_name::<T>(), id),
                )),
            },
            Some(None) | None => Err(commands::Error::NotFound(format!(
                "{} with id {}",
                std::any::type_name::<T>(),
                id
            ))),
        }
    }

    /// Tests if any entry in the collection matches a predicate.
    fn any(&self, mut predicate: impl FnMut(&T) -> bool) -> bool {
        self.entries.iter().any(|entry| match entry {
            None => false,
            Some((item, _)) => predicate(item),
        })
    }

    /// Searches for an entry in the collection that satisfies a predicate.
    fn find(&self, mut predicate: impl FnMut(&T) -> bool) -> Option<DBEntry<'_, T>> {
        self.entries
            .iter()
            .enumerate()
            .find(|(_, entry)| match entry {
                Some((item, DBStatus::Unchanged | DBStatus::Edited)) => predicate(item),
                _ => false,
            })
            .map(|(index, entry)| DBEntry {
                id: index as u64,
                contents: match entry {
                    None => panic!(),
                    Some((item, _)) => item,
                },
            })
    }

    /// Searches for an entry in the collection that satisfies a predicate. (mutably)
    fn find_mut(&mut self, mut predicate: impl FnMut(&T) -> bool) -> Option<MutDBEntry<'_, T>> {
        match self
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| match entry {
                Some((item, DBStatus::Unchanged | DBStatus::Edited)) => predicate(item),
                _ => false,
            }) {
            Some((index, entry)) => {
                let contents = entry.as_mut().unwrap();
                contents.1 = DBStatus::Edited;
                Some(MutDBEntry {
                    id: index as u64,
                    contents: &mut contents.0,
                })
            }
            None => None,
        }
    }

    /// Gets all entries from the collection in a `Vec`.
    fn get_all(&self) -> Vec<DBEntry<'_, T>> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| match entry {
                None => None,
                Some((item, status)) => match status {
                    DBStatus::ToBeDeleted | DBStatus::BeingDeleted => None,
                    DBStatus::Unchanged | DBStatus::Edited => Some(DBEntry {
                        id: index as u64,
                        contents: item,
                    }),
                },
            })
            .collect()
    }

    /// Adds a new entry to the collection.
    fn add(&mut self, thing: T) -> u64 {
        let new_entry = Some((thing, DBStatus::Edited));
        let iter = self.entries.iter_mut();
        match iter.enumerate().find(|(_i, e)| e.is_none()) {
            Some((index, entry)) => {
                *entry = new_entry;
                index as u64
            }
            None => {
                self.entries.push(new_entry);
                self.entries.len() as u64 - 1
            }
        }
    }

    /// Deletes an entry from the collection
    fn delete(&mut self, id: u64) -> Result<(), commands::Error> {
        match self.entries.get_mut(id as usize) {
            None | Some(None) => Err(commands::Error::NotFound(format!(
                "{} with id {}",
                type_name::<T>(),
                id
            ))),
            Some(Some((_, status))) => match status {
                DBStatus::ToBeDeleted | DBStatus::BeingDeleted => Err(commands::Error::NotFound(
                    format!("{} with id {}", type_name::<T>(), id),
                )),
                DBStatus::Edited | DBStatus::Unchanged => {
                    *status = DBStatus::ToBeDeleted;
                    Ok(())
                }
            },
        }
    }

    /// Deletes all entries from the collection
    fn delete_all(&mut self) {
        for entry in self.entries.iter_mut().flatten() {
            entry.1 = DBStatus::ToBeDeleted;
        }
    }

    /// Extracts all changes in the collection for saving them to disk.
    fn extract_changes(&mut self) -> Vec<ClonedDBEntry<T>> {
        let mut changes = Vec::new();
        for (index, entry) in &mut self.entries.iter_mut().enumerate() {
            if let Some((item, status)) = entry
                && matches!(status, DBStatus::Edited)
            {
                changes.push(ClonedDBEntry {
                    id: index as u64,
                    contents: item.clone(),
                });
                *status = DBStatus::Unchanged;
            }
        }
        changes
    }

    /// Confirms deletions.
    fn clear_pending_deletions(&mut self) {
        for entry in &mut self.entries {
            if let Some((_, status)) = entry
                && matches!(status, DBStatus::BeingDeleted)
            {
                *entry = None;
            }
        }
    }

    /// Extracts all deletions in the collection for saving them to disk.
    fn extract_deletions(&mut self) -> Vec<u64> {
        let mut deletions = Vec::new();
        for (index, entry) in &mut self.entries.iter_mut().enumerate() {
            if let Some((_, status)) = entry
                && matches!(status, DBStatus::ToBeDeleted)
            {
                deletions.push(index as u64);
                *status = DBStatus::BeingDeleted;
            }
        }
        deletions
    }

    /// Returns whether the collection is empty.
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Some bonsaidb thing to make the db work
#[derive(Schema)]
#[schema(name="engine", collections=[Session, PlayerEntry, ChallengeEntry, ZoneEntry, SectorEntry, PastGameEntry, PictureEntry, ChallengeSetEntry])]
struct EngineSchema {}

#[derive(Debug, Collection, Serialize, Deserialize, Clone)]
#[collection(name = "picture")]
pub enum PictureEntry {
    Profile { thumb: RawPicture, full: RawPicture },
    ChallengePicture(RawPicture),
}

impl PictureEntry {
    fn new_profile(image: image::DynamicImage) -> Result<Self, image::ImageError> {
        let (x, y, width, height) = if image.width() > image.height() {
            (
                (image.width() - image.height()) / 2,
                0,
                image.height(),
                image.height(),
            )
        } else {
            (
                0,
                (image.height() - image.width()) / 2,
                image.width(),
                image.width(),
            )
        };
        let small = image
            .crop_imm(x, y, width, height)
            .thumbnail_exact(192, 192);
        Ok(Self::Profile {
            thumb: small.try_into()?,
            full: image.try_into()?,
        })
    }

    fn new_challenge_picture(picture: RawPicture) -> Self {
        Self::ChallengePicture(picture)
    }
}

/// The representation of a player in the db
#[derive(Debug, Collection, Serialize, Deserialize, Clone)]
#[collection(name = "player")]
pub struct PlayerEntry {
    #[serde(default)]
    picture: Option<u64>,
    name: String,
    passphrase: String,
    discord_id: Option<u64>,
    #[serde(default)]
    phone_number: Option<String>,
    session: Option<u64>,
    #[serde(default)]
    last_location: Option<MinimalLocation>,
}

impl PlayerEntry {
    /// Converts the engine-internal `PlayerEntry` type into a sendable truinlag `Player` type
    pub fn to_sendable(&self, id: u64) -> libtruinlag::Player {
        libtruinlag::Player {
            name: self.name.clone(),
            session: self.session,
            id,
            picture_id: self.picture,
            phone_number: self.phone_number.clone(),
        }
    }
}

fn false_fn() -> bool {
    false
}

/// The representation of a zone in the db
#[derive(Debug, Clone, Collection, Serialize, Deserialize)]
#[collection(name = "zone")]
pub struct ZoneEntry {
    /// The zone number, i.e. `110`
    pub zone: u64,
    pub num_conn_zones: u64,
    pub num_connections: u64,
    /// Whether a train passes through the zone, i.e. whether you can get from one ZVV zone to
    /// another ZVV zone through this one by train.
    pub train_through: bool,
    /// This is true for a few zones that are especially annoying to reach. Generally is set if the
    /// zone has no trains.
    pub mongus: bool,
    /// Is set for zones that contain the terminal stop of a line which has its other terminal stop
    /// within the ZVV and runs completely within the ZVV. Used for a challenge.
    pub s_bahn_zone: bool,
    /// Travel duration to every other zone. Key is the target zone id and value is the time in
    /// minutes required to travel there.
    pub minutes_to: HashMap<u64, u64>,
    /// The ids of the sectors that are 'close'. During ZKaff generation, if the team has no sector
    /// but a zone, only challenges in close sectors will be generated.
    #[serde(default)]
    pub sectors: Vec<u64>,
    /// Whether zoneable challenges can be generated with this zone
    #[serde(default = "false_fn")]
    pub zoneable: bool,
}

impl ZoneEntry {
    /// Converts the engine-internal `ZoneEntry` type into a sendable truinlag `Zone` type
    pub fn to_sendable(
        &self,
        id: u64,
        sector_db: &DBMirror<SectorEntry>,
    ) -> Result<Zone, commands::Error> {
        Ok(Zone {
            zone: self.zone,
            num_conn_zones: self.num_conn_zones,
            num_connections: self.num_connections,
            train_through: self.train_through,
            mongus: self.mongus,
            s_bahn_zone: self.s_bahn_zone,
            zoneable: self.zoneable,
            minutes_to: self.minutes_to.clone(),
            close_sectors: {
                let mut sectors = Vec::new();
                for s in &self.sectors {
                    sectors.push({
                        let sector = sector_db.get(*s).map_err(|_| {
                            error!("Couldn't find Sector with id {} in db while making Zone with id {} sendable, maybe it was improperly removed?", s, id);
                            commands::Error::InternalError})?; sector.contents.to_sendable(sector.id)});
                }
                sectors
            },
            id,
        })
    }

    /// Calculates the zone's zonic kaffness based on a config.
    pub fn zonic_kaffness(&self, config: &Config) -> u64 {
        let zonic_kaffness = ((6_f64 - self.num_conn_zones as f64)
            * config.points_per_connected_zone_less_than_6 as f64
            + (6_f64 - (self.num_connections as f64).sqrt())
                * config.points_per_bad_connectivity_index as f64
            + if self.train_through {
                0_f64
            } else {
                config.points_for_no_train as f64
            }
            + if self.mongus {
                config.points_for_mongus as f64
            } else {
                0_f64
            })
        .floor();
        if zonic_kaffness > 0_f64 {
            zonic_kaffness as u64
        } else {
            error!(
                "Engine: zonic kaffness for zone {} <= 0, using 0 instead",
                self.zone
            );
            0
        }
    }

    pub fn zones_with_distance(&self, range: Range<u64>) -> Vec<u64> {
        self.minutes_to
            .iter()
            .filter_map(|(to, t)| if range.contains(t) { Some(*to) } else { None })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Collection)]
#[collection(name = "sector")]
pub struct SectorEntry {
    pub name: char,
    pub neighbours: Vec<u64>,
}

impl SectorEntry {
    fn to_sendable(&self, id: u64) -> Sector {
        Sector {
            name: self.name,
            neighbours: self.neighbours.clone(),
            id,
        }
    }
}

/// The representation of a running game in the db
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InGame {
    name: String,
    start_time: chrono::DateTime<chrono::Local>,
    mode: Mode,
    #[serde(default)]
    timer: TimerHook,
}

impl InGame {
    /// Converts the engine-internal `InGame` type into a sendable truinlag `Game` type
    pub fn to_sendable(&self) -> libtruinlag::Game {
        libtruinlag::Game {
            name: self.name.clone(),
            date: self.start_time.date_naive(),
            mode: self.mode,
        }
    }
}

/// The representation of a past game in the db
#[derive(Debug, Clone, Serialize, Deserialize, Collection)]
#[collection(name = "past game")]
struct PastGameEntry {
    name: String,
    start_time: chrono::DateTime<chrono::Local>,
    end_time: chrono::DateTime<chrono::Local>,
    mode: Mode,
    teams: Vec<PastTeam>,
}

impl PastGameEntry {
    fn new(game: InGame, teams: Vec<TeamEntry>, end_time: chrono::DateTime<chrono::Local>) -> Self {
        Self {
            name: game.name,
            start_time: game.start_time,
            end_time,
            mode: game.mode,
            teams: teams.iter().cloned().map(|t| t.into()).collect(),
        }
    }

    /// Create a past game from a running game with the assumption that it is ending as the
    /// function is called.
    fn new_now(game: InGame, teams: Vec<TeamEntry>) -> Self {
        Self::new(game, teams, chrono::Local::now())
    }

    fn to_info(&self, id: u64) -> PastGameInfo {
        PastGameInfo {
            name: self.name.clone(),
            date: self.start_time.date_naive(),
            id,
        }
    }

    fn to_sendable(
        &self,
        id: u64,
        player_db: &DBMirror<PlayerEntry>,
    ) -> Result<PastGame, commands::Error> {
        Ok(PastGame {
            start_time: self.start_time.timestamp(),
            end_time: self.end_time.timestamp(),
            mode: self.mode,
            teams: self
                .teams
                .iter()
                .map(|t| t.to_sendable(player_db))
                .collect::<Result<_, _>>()?,
            id,
            events: {
                let mut unsorted: Vec<Event> = self
                    .teams
                    .iter()
                    .enumerate()
                    .flat_map(|(i, t)| {
                        t.periods
                            .iter()
                            .filter_map(|p| match p.context.clone() {
                                PeriodContext::CompletedChallenge {
                                    title,
                                    description,
                                    translated_titles,
                                    translated_descriptions,
                                    zone: _,
                                    points,
                                    id,
                                    not_completed,
                                } => Some(Event::Complete {
                                    challenge: Challenge {
                                        title,
                                        description,
                                        translated_titles,
                                        translated_descriptions,
                                        points,
                                        id,
                                    },
                                    not_completed,
                                    completer_id: i,
                                    time: p.end_time.num_seconds_from_midnight(),
                                    picture_ids: p.pictures.clone(),
                                    location: MinimalLocation {
                                        latitude: p.end_location.0,
                                        longitude: p.end_location.1,
                                        timestamp: p.end_time.timestamp(),
                                    },
                                }),
                                PeriodContext::Caught {
                                    catcher_team,
                                    bounty,
                                    not_completed,
                                    catcher_period_id: _,
                                } => Some(Event::Catch {
                                    catcher_id: catcher_team,
                                    caught_id: i,
                                    bounty,
                                    time: p.end_time.num_seconds_from_midnight(),
                                    picture_ids: p.pictures.clone(),
                                    location: MinimalLocation {
                                        latitude: p.end_location.0,
                                        longitude: p.end_location.1,
                                        timestamp: p.end_time.timestamp(),
                                    },
                                    not_completed,
                                }),
                                _ => None,
                            })
                            .collect::<Vec<Event>>()
                    })
                    .collect();
                unsorted.sort();
                unsorted
            },
        })
    }
}

/// The representation of a team that particitated in a past game in the db
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PastTeam {
    name: String,
    #[serde(default)]
    picture: Option<u64>,
    players: Vec<u64>,
    discord_channel: Option<u64>,
    end_role: TeamRole,
    colour: Colour,
    points: u64,
    bounty: u64,
    end_zone_id: u64,
    start_location: Option<(f32, f32)>,
    end_location: Option<(f32, f32)>,
    end_challenges: Vec<InOpenChallenge>,
    periods: Vec<PastPeriod>,
    #[serde(default)]
    loaction_history: Vec<MinimalLocation>,
    #[serde(default)]
    grace_period_end: Option<i64>,
}

/// The representation of a thing that a team that particitated in a past game once did in the db
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PastPeriod {
    pub context: PeriodContext,
    pub end_time: chrono::DateTime<chrono::Local>,
    pub end_location: (f32, f32),
    #[serde(default)]
    pub pictures: Vec<u64>,
}

impl From<TeamEntry> for PastTeam {
    fn from(value: TeamEntry) -> Self {
        let start_location = value.locations.first();
        let start_location = start_location.map(|v| (v.latitude, v.longitude));
        let end_location = value.locations.last();
        let end_location = end_location.map(|v| (v.latitude, v.longitude));
        Self {
            name: value.name,
            picture: value.picture,
            players: value.players,
            discord_channel: value.discord_channel,
            end_role: value.role,
            colour: value.colour,
            points: value.points,
            bounty: value.bounty,
            end_zone_id: value.current_zone_id,
            start_location,
            end_location,
            end_challenges: value.challenges,
            periods: value
                .periods
                .iter()
                .map(|p| PastPeriod {
                    context: p.context.clone(),
                    end_time: chrono::Local::now().with_time(p.end_time).unwrap(),
                    end_location: value
                        .locations
                        .get(p.location_end_index)
                        .map(|l| (l.latitude, l.longitude))
                        .unwrap_or((0.0, 0.0)),
                    pictures: p.pictures.clone(),
                })
                .collect(),
            loaction_history: value.locations,
            grace_period_end: value.grace_period_end.map(|hook| hook.end_time.timestamp()),
        }
    }
}

impl PastTeam {
    fn to_sendable(&self, player_db: &DBMirror<PlayerEntry>) -> Result<Team, commands::Error> {
        Ok(Team {
            role: self.end_role,
            name: self.name.clone(),
            picture_id: self.picture,
            id: 0,
            colour: self.colour,
            bounty: self.bounty,
            points: self.points,
            players: self
                .players
                .iter()
                .map(|p| player_db.get(*p).map(|e| e.contents.to_sendable(e.id)))
                .collect::<Result<Vec<_>, commands::Error>>()?,
            challenges: self
                .end_challenges
                .iter()
                .map(InOpenChallenge::to_sendable)
                .collect(),
            completed_challenges: self
                .periods
                .iter()
                .filter_map(|p| match p.context.clone() {
                    PeriodContext::CompletedChallenge {
                        not_completed,
                        title,
                        description,
                        translated_titles,
                        translated_descriptions,
                        zone: _,
                        points,
                        id,
                    } => Some(CompletedChallenge {
                        title,
                        description,
                        translated_titles,
                        translated_descriptions,
                        points,
                        id,
                        time: p.end_time.time().num_seconds_from_midnight(),
                        not_completed,
                        picture_ids: p.pictures.clone(),
                    }),
                    _ => None,
                })
                .collect(),
            location: self.end_location.map(|l| DetailedLocation {
                latitude: l.0,
                longitude: l.1,
                accuracy: 0,
                heading: 0_f32,
                speed: 0_f32,
                timestamp: 0,
            }),
            grace_period_end: self.grace_period_end,
            period_id: self.periods.len(),
        })
    }
}
