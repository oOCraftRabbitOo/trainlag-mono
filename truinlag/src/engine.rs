use crate::{
    ClonedDBEntry, DBMirror, EngineContext, EngineSchema, MutDBEntry, PastGameEntry, PictureEntry,
    PlayerEntry, SectorEntry, SessionContext, TimerTracker, ZoneEntry,
    challenge::{ChallengeEntry, ChallengeSetEntry},
    runtime::{
        InternEngineCommand, InternEngineResponse, InternEngineResponsePackage,
        InternEngineResponseResult, RuntimeRequest,
    },
    session::{self, Session},
};
use bonsaidb::{
    core::{
        connection::AsyncConnection, connection::StorageConnection, schema::SerializedCollection,
        transaction::Transaction,
    },
    local::{
        AsyncDatabase, Database, Storage,
        config::{self, Builder},
    },
};
use libtruinlag::{
    commands::{
        BroadcastAction::*, EngineAction::*, EngineResponse, Error::*, ResponseAction::*, *,
    },
    *,
};
use log::{debug, error, info, trace, warn};
use partially::Partial;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{
    sync::Notify,
    time::{Duration, sleep},
};

/// A helper function for engine autosaves that provides a shorthand for overwriting multiple
/// entries in a transaction.
fn vec_overwrite_in_transaction<T>(
    entries: Vec<ClonedDBEntry<T>>,
    transaction: &mut Transaction,
) -> Result<(), bonsaidb::core::Error>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64> + 'static,
    T: Clone,
{
    let mut ret = Ok(());
    for entry in entries {
        match entry
            .contents
            .overwrite_in_transaction(&entry.id, transaction)
        {
            Ok(()) => (),
            Err(err) => {
                error!(
                    "Engine: something went wrong during overwrite_in_transaction in the autosave: {}",
                    err
                );
                ret = Err(err);
            }
        }
    }
    ret
}

/// A helper function for engine autosaves that provides a shorthand for deleting multiple entries
/// in a transaction.
async fn vec_delete_in_transaction<T>(
    entries: Vec<u64>,
    transaction: &mut Transaction,
    db: &AsyncDatabase,
) -> Result<(), bonsaidb::core::Error>
where
    T: SerializedCollection<Contents = T, PrimaryKey = u64> + 'static,
    T: Clone,
{
    for entry in T::get_multiple_async(&entries, db).await? {
        entry.delete_in_transaction(transaction)?;
    }
    Ok(())
}

/// The engine is the core of truinlag that handles all requests and keeps tabs on the database.
///
/// # In the abstract
///
/// TrainLag is a game where, at the core, all commands have to be executed sequentially. For
/// example, if one team catches another, it must be ensured that that operation is fully completed
/// before anything else happens, like a different team trying to catch that same team. Otherwise,
/// undefined behaviour may occur. At the same time, TrainLag is asynchronous, as many different
/// clients are connected to truinlag at the same. The engine is meant to handle one request after
/// another according to my specially cooked request-response-broadcast model, while the entirety
/// of the runtime exists solely to accomodate the engine, such that the engine never has to wait.
///
/// # In practice
///
/// The engine has to manage the database, which stores the current game state and player
/// information and such, but accessing it is way too slow for practical use. Thus, the engine
/// holds mirrors of frequently accessed database collections in memory and periodically autosaves
/// them. Otherwise, it just holds the database connection and some control data, like
/// `changes_since_save`.
#[allow(dead_code)]
pub struct Engine {
    db: Database,
    changes_since_save: bool, // technically redundant, I think

    sessions: DBMirror<Session>,
    challenges: DBMirror<ChallengeEntry>,
    challenge_sets: DBMirror<ChallengeSetEntry>,
    zones: DBMirror<ZoneEntry>,
    sectors: DBMirror<SectorEntry>,
    players: DBMirror<PlayerEntry>,
    past_games: DBMirror<PastGameEntry>,
    pictures: DBMirror<PictureEntry>,

    // pictures: Vec<u64>,
    autosave_in_progress: Arc<AtomicBool>,
    autosave_done: Arc<Notify>,
    timer_tracker: TimerTracker,
}

impl Engine {
    /// Initialises the engine and loads the database from `storage_path`.
    ///
    /// # Panics
    ///
    /// This function panics on database errors, like when a corrupted database is found.
    ///
    /// # Examples
    ///
    /// ```
    /// let mut engine = engine::Engine::init(std::Path::new("truintabase"));
    /// let engine_response = engine.vroom(
    ///     InternEngineCommand::Command(
    ///         truinlag::commands::EngineCommand::GetState
    ///     )
    /// );
    /// ```
    pub fn init(storage_path: &Path) -> Self {
        info!("Engine: initialising...");
        info!("Engine: opening database...");
        let db = Storage::open(
            config::StorageConfiguration::new(storage_path)
                .with_schema::<EngineSchema>()
                .unwrap(),
        )
        .unwrap()
        .create_database::<EngineSchema>("engine", true)
        .unwrap();

        // let pictures = PictureEntry::all(&db)
        //     .query() // this is dogshit but I don't know what else to do
        //     .unwrap()
        //     .iter()
        //     .map(|doc| doc.header.id)
        //     .collect();

        info!("Engine: loading challenges...");
        let challenges = DBMirror::from_db(&db);
        info!("Engine: loading challenge sets...");
        let challenge_sets = DBMirror::from_db(&db);
        info!("Engine: loading zones...");
        let zones = DBMirror::from_db(&db);
        info!("Engine: loading sectors...");
        let sectors = DBMirror::from_db(&db);
        info!("Engine: loading sessions...");
        let sessions: DBMirror<Session> = DBMirror::from_db(&db);
        info!("Engine: loading players...");
        let players = DBMirror::from_db(&db);
        info!("Engine: loading past games...");
        let past_games = DBMirror::from_db(&db);
        info!("Engine: loading pictures...");
        let pictures = DBMirror::from_db(&db);
        info!("Engine: done!");

        // let sessionista = sessions.get_all();
        // for session in sessionista {
        //     println!("Size of session {}:", session.contents.name);
        //     let mut teams_size = 0;
        //     for team in &session.contents.teams {
        //         let mut team_size = 0;
        //         println!("Size of team {}:", team.name);
        //         let locations_size = team.locations.capacity() * size_of::<(f64, f64, NaiveTime)>();
        //         println!("Locations: {}", locations_size);
        //         let periods_size = team.periods.capacity() * size_of::<Period>();
        //         println!("Periods: {}", periods_size);
        //         team_size += locations_size + periods_size;
        //         team_size += size_of::<TeamEntry>();
        //         println!("Total: {}", team_size);
        //         teams_size += team_size;
        //         let mut size = size_of_val(team); // Stack part
        //         size += team.name.capacity(); // String heap
        //         size += team.players.capacity() * std::mem::size_of::<u64>();
        //         size += team.locations.capacity() * std::mem::size_of::<(f64, f64, NaiveTime)>();
        //         size += team.challenges.capacity() * std::mem::size_of::<InOpenChallenge>();
        //         size += team.periods.capacity() * std::mem::size_of::<Period>();
        //         println!("Other total: {}\n", size);
        //     }
        //     println!("\nTotal: {}", teams_size + size_of::<Session>());
        // }

        Engine {
            db,
            changes_since_save: false,
            challenges,
            challenge_sets,
            zones,
            sectors,
            sessions,
            players,
            past_games,
            pictures,
            autosave_in_progress: Arc::new(AtomicBool::new(false)),
            autosave_done: Arc::new(Notify::new()),
            timer_tracker: TimerTracker::new(),
        }
    }

    /// This is used to initialise the autosaves, timers and alarms.
    ///
    /// The autosaves are handled in a way where the engine autosaves when it receives an autosave
    /// signal. After completing the save, it sends itself another autosave signal on a timer. This
    /// function provides an initial timer for an autosave signal and should therefore only be
    /// called once. This method will also restart all timers and alarms that may have been running
    /// before the last shutdown.
    pub fn setup(&mut self) -> InternEngineResponsePackage {
        let mut requests = Vec::new();
        // get requests from team grace periods and games
        for session in self.sessions.get_all() {
            requests.append(&mut session.contents.setup())
        }
        // set the timer_tracker id
        self.timer_tracker.current_id = requests
            .iter()
            .max_by(|&r1, &r2| r1.id().cmp(&r2.id()))
            .map(|r| r.id())
            .unwrap_or(0);
        // create the autosave timer
        requests.push(
            self.timer_tracker
                .timer(chrono::TimeDelta::seconds(2), InternEngineCommand::AutoSave)
                .0,
        );
        InternEngineResponsePackage {
            response: InternEngineResponse::DirectResponse(ResponseAction::Success.into()),
            runtime_requests: Some(requests),
        }
    }

    /// This function fulfills engine requests and thereby modifies the game state and returns
    /// responses and broadcasts.
    pub fn vroom(&mut self, command: InternEngineCommand) -> InternEngineResponsePackage {
        // The engine can receive many kinds of commands, some from the runtime (and itself, with a
        // delay for example) and some from actual clients. All cases are categorised within the
        // `InternEngineCommand` enum.
        let start_time = std::time::Instant::now();
        let response = match command {
            // These are cases from actual external clients. For readability, they are passed to
            // helper functions.
            InternEngineCommand::Command(command) => {
                self.changes_since_save = true;
                // There are global and session-specific commands. If a command has a session, then
                // the action is handled by the corresponding session (which is saved within the
                // engine).
                match self.handle_action(*command) {
                    Ok(pkg) => pkg,
                    Err(err) => Error(err).into(),
                }
            }

            InternEngineCommand::TeamLeftGracePeriod {
                session_id,
                team_id,
            } => {
                let context = EngineContext {
                    player_db: &mut self.players,
                    challenge_db: &self.challenges,
                    challenge_set_db: &self.challenge_sets,
                    zone_db: &self.zones,
                    past_game_db: &mut self.past_games,
                    picture_db: &mut self.pictures,
                    timer_tracker: &mut self.timer_tracker,
                    sector_db: &mut self.sectors,
                };
                match self.sessions.get_mut(session_id) {
                    Err(_) => Success.into(), // = do nothing
                    Ok(session) => session
                        .contents
                        .team_left_grace_period(team_id, session_id, context),
                }
            }

            InternEngineCommand::UploadedImages(pictures_added) => {
                UploadedPictures(pictures_added).into()
            }

            InternEngineCommand::MadeTeamProfile {
                session_id,
                team_id,
                pfp,
            } => match pfp {
                Ok(pfp) => match self.sessions.get_mut(session_id) {
                    Ok(session) => match session.contents.teams.get_mut(team_id) {
                        Some(team) => {
                            team.picture = Some(self.pictures.add(pfp));
                            Success
                        }
                        None => Error(NotFound(format!("team with id {}", team_id))),
                    },
                    Err(err) => Error(err),
                },
                Err(err) => Error(err),
            }
            .into(),

            InternEngineCommand::MadePlayerProfile { player_id, pfp } => match pfp {
                Ok(pfp) => match self.players.get_mut(player_id) {
                    Ok(player) => {
                        player.contents.picture = Some(self.pictures.add(pfp));
                        Success
                    }
                    Err(err) => Error(err),
                },
                Err(err) => Error(err),
            }
            .into(),

            InternEngineCommand::AutoSave => {
                if self.changes_since_save {
                    self.autosave_in_progress.store(true, Ordering::Relaxed); // might not be used
                    let db = self.db.to_async(); // the db is stored as blocking bc idk

                    // what follows here is some ugly code repetition, which i should probably get
                    // rid of at some point...
                    let player_changes = self.players.extract_changes();
                    self.players.clear_pending_deletions();
                    let _ = self.players.extract_deletions(); // We never delete players

                    let session_changes = self.sessions.extract_changes();
                    self.sessions.clear_pending_deletions();
                    let session_deletions = self.sessions.extract_deletions();

                    let challenge_changes = self.challenges.extract_changes();
                    self.challenges.clear_pending_deletions();
                    let challenge_deletions = self.challenges.extract_deletions();

                    let challenge_set_changes = self.challenge_sets.extract_changes();
                    self.challenge_sets.clear_pending_deletions();
                    let challenge_set_deletions = self.challenge_sets.extract_deletions();

                    let zone_changes = self.zones.extract_changes();
                    self.zones.clear_pending_deletions();
                    let zone_deletions = self.zones.extract_deletions();

                    let sector_changes = self.sectors.extract_changes();
                    self.sectors.clear_pending_deletions();
                    let sector_deletions = self.sectors.extract_deletions();

                    let picture_changes = self.pictures.extract_changes();
                    self.pictures.clear_pending_deletions();
                    let picture_deletions = self.pictures.extract_deletions();

                    let past_game_changes = self.past_games.extract_changes();
                    self.past_games.clear_pending_deletions();
                    let past_game_deletions = self.past_games.extract_deletions();

                    self.changes_since_save = false;

                    let autosave_in_progress = self.autosave_in_progress.clone();
                    let autosave_done = self.autosave_done.clone();

                    InternEngineResponsePackage {
                        response: Success.into(),
                        runtime_requests: Some(vec![RuntimeRequest::RawLoopback(tokio::spawn(
                            async move {
                                let now = tokio::time::Instant::now();
                                let mut transaction = Transaction::new();
                                vec_overwrite_in_transaction(player_changes, &mut transaction)
                                    .unwrap();
                                vec_overwrite_in_transaction(session_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<Session>(
                                    session_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(challenge_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<ChallengeEntry>(
                                    challenge_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(
                                    challenge_set_changes,
                                    &mut transaction,
                                )
                                .unwrap();
                                vec_delete_in_transaction::<ChallengeSetEntry>(
                                    challenge_set_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(zone_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<ZoneEntry>(
                                    zone_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(sector_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<SectorEntry>(
                                    sector_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(picture_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<PictureEntry>(
                                    picture_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();
                                vec_overwrite_in_transaction(past_game_changes, &mut transaction)
                                    .unwrap();
                                vec_delete_in_transaction::<PastGameEntry>(
                                    past_game_deletions,
                                    &mut transaction,
                                    &db,
                                )
                                .await
                                .unwrap();

                                match transaction.apply_async(&db).await {
                                    Ok(_) => {}
                                    Err(err) => {
                                        error!(
                                            "Engine Autosave: \
                                            AUTOSAVE FAILED HIGH ALERT YOU ARE ALL FUCKED NOW \
                                            (in {} ms): {}",
                                            now.elapsed().as_millis(),
                                            err
                                        );
                                        panic!("autosave failed")
                                    }
                                }

                                match db.compact().await {
                                    Ok(_) => {}
                                    Err(err) => {
                                        error!(
                                            "Engine Autosave: \
                                            failed to compact the database: {}",
                                            err
                                        )
                                    }
                                }

                                let milis = now.elapsed().as_millis();
                                debug!("Autosaved in {} ms", milis);

                                autosave_in_progress.store(false, Ordering::Relaxed);
                                autosave_done.notify_waiters();
                                sleep(Duration::from_secs(1)).await;
                                InternEngineCommand::AutoSave
                            },
                        ))]),
                    }
                } else {
                    // manual timer creation, since automatically created timers get killed during
                    // shutdown
                    RuntimeRequest::RawLoopback(tokio::spawn(async {
                        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
                        InternEngineCommand::AutoSave
                    }))
                    .into()
                }
            }
        };
        let duration = start_time.elapsed();
        if duration.as_millis() > 10 {
            warn!("A command took {}ms to complete.", duration.as_millis());
        }
        response
    }

    fn get_contexed_session(
        &mut self,
        session_id: u64,
    ) -> Result<(SessionContext<'_>, MutDBEntry<'_, Session>), commands::Error> {
        let session = self.sessions.get_mut(session_id)?;
        Ok((
            session.contents.context(
                EngineContext {
                    player_db: &mut self.players,
                    challenge_db: &self.challenges,
                    challenge_set_db: &self.challenge_sets,
                    zone_db: &self.zones,
                    past_game_db: &mut self.past_games,
                    picture_db: &mut self.pictures,
                    timer_tracker: &mut self.timer_tracker,
                    sector_db: &mut self.sectors,
                },
                session_id,
            ),
            session,
        ))
    }

    fn get_all_zones(&self) -> InternEngineResponseResult {
        Ok(SendZones(
            self.zones
                .get_all()
                .iter()
                .map(|z| z.contents.to_sendable(z.id, &self.sectors))
                .collect::<Result<Vec<Zone>, commands::Error>>()?,
        )
        .into())
    }

    #[allow(clippy::too_many_arguments)]
    fn add_zone(
        &mut self,
        zone: u64,
        num_conn_zones: u64,
        num_connections: u64,
        train_through: bool,
        mongus: bool,
        s_bahn_zone: bool,
        zoneable: bool,
    ) -> InternEngineResponsePackage {
        self.zones.add(ZoneEntry {
            zone,
            num_conn_zones,
            num_connections,
            train_through,
            mongus,
            s_bahn_zone,
            minutes_to: HashMap::new(),
            sectors: Vec::new(),
            zoneable,
        });
        Success.into()
    }

    fn add_minutes_to(
        &mut self,
        from_zone: u64,
        to_zone: u64,
        minutes: u64,
    ) -> InternEngineResponseResult {
        let _ = self.zones.get(to_zone)?;
        self.zones
            .get_mut(from_zone)?
            .contents
            .minutes_to
            .insert(to_zone, minutes);
        Ok(Success.into())
    }

    fn get_raw_challenges(&self) -> InternEngineResponsePackage {
        SendRawChallenges(
            self.challenges
                .get_all()
                .iter()
                .filter_map(|c| {
                    c.contents
                        .to_sendable(
                            c.id,
                            &self.challenge_sets.get_all(),
                            &self.zones.get_all(),
                            &self.sectors,
                        )
                        .ok()
                })
                .collect(),
        )
        .into()
    }

    fn set_raw_challenge(&mut self, challenge: InputChallenge) -> InternEngineResponseResult {
        match challenge.id {
            Some(id) => {
                *self.challenges.get_mut(id)?.contents = challenge.clone().into();
                Ok(Success.into())
            }
            None => Err(BadData(
                "the supplied challenge doesn't have an id. \
                    this can happen because the RawChallenge::new() method doesn't assign an id. \
                    challenges sent from truinlag have an id."
                    .into(),
            )),
        }
    }

    fn delete_all_challenges(&mut self) -> InternEngineResponsePackage {
        self.challenges.delete_all();
        self.zones.delete_all();
        Success.into()
    }

    fn get_player_by_passphrase(&self, passphrase: String) -> InternEngineResponsePackage {
        match self.players.find(|p| p.passphrase == passphrase) {
            None => Error(NotFound(format!("player with passphrase {}", passphrase))).into(),
            Some(player) => Player(player.contents.to_sendable(player.id)).into(),
        }
    }

    fn add_raw_challenge(&mut self, challenge: InputChallenge) -> InternEngineResponsePackage {
        let entry: ChallengeEntry = challenge.clone().into();
        self.challenges.add(entry);
        Success.into()
    }

    fn add_session(&mut self, name: String, mode: Mode) -> InternEngineResponsePackage {
        if self.sessions.any(|s| s.name == name) {
            ResponseAction::Error(commands::Error::AlreadyExists).into()
        } else {
            self.sessions.add(Session::new(name, mode));
            Success.into()
        }
    }

    fn add_player(
        &mut self,
        name: String,
        discord_id: Option<u64>,
        passphrase: String,
        session: Option<u64>,
    ) -> InternEngineResponsePackage {
        if self.players.any(|p| p.passphrase == passphrase) {
            Error(AlreadyExists).into()
        } else {
            self.players.add(PlayerEntry {
                picture: None,
                phone_number: None,
                name,
                discord_id,
                passphrase,
                session,
                last_location: None,
            });
            Success.into()
        }
    }

    fn set_player_session(
        &mut self,
        player: u64,
        session: Option<u64>,
    ) -> InternEngineResponseResult {
        let i_player = self.players.get_mut(player)?;
        let old_session = i_player.contents.session;
        if old_session == session {
            Ok(Success.into())
        } else {
            if let Some(tbr_session) = old_session {
                match self.sessions.get_mut(tbr_session) {
                    Err(_) => {
                        warn!(
                            "Engine: couldn't find session with id {} of player {}",
                            tbr_session, i_player.id
                        )
                    }
                    Ok(tbr_session) => {
                        for team in &mut tbr_session.contents.teams {
                            team.players.retain(|p| p != &i_player.id);
                        }
                    }
                }
            }
            match session {
                None => {
                    i_player.contents.session = None;
                    i_player.contents.last_location = None;
                    Ok(EngineResponse {
                        response_action: Success,
                        broadcast_action: Some(PlayerChangedSession {
                            player: i_player.contents.to_sendable(i_player.id),
                            from_session: old_session,
                            to_session: session,
                        }),
                    }
                    .into())
                }
                Some(session) => {
                    let _ = self.sessions.get(session)?;
                    i_player.contents.session = Some(session);
                    i_player.contents.last_location = None;
                    Ok(EngineResponse {
                        response_action: Success,
                        broadcast_action: Some(PlayerChangedSession {
                            player: i_player.contents.to_sendable(i_player.id),
                            from_session: old_session,
                            to_session: Some(session),
                        }),
                    }
                    .into())
                }
            }
        }
    }

    fn set_player_name(&mut self, player: u64, name: String) -> InternEngineResponseResult {
        self.players.get_mut(player)?.contents.name = name;
        Ok(Success.into())
    }

    fn set_player_passphrase(
        &mut self,
        player: u64,
        passphrase: String,
    ) -> InternEngineResponseResult {
        self.players.get_mut(player)?.contents.passphrase = passphrase;
        Ok(Success.into())
    }

    fn remove_player(&mut self, player_id: u64) -> InternEngineResponseResult {
        // Note that this doesn't actually remove the player from the db, it just
        // removes all references to them from all sessions and removes their
        // passphrase.
        let player = self.players.get_mut(player_id)?;
        player.contents.passphrase = String::from("");
        player.contents.name = String::from("removed");
        player.contents.picture = None;
        player.contents.discord_id = None;
        player.contents.phone_number = None;
        player.contents.session = None;
        player.contents.last_location = None;
        Ok(Success.into())
    }

    fn ping(&self, payload: Option<String>) -> InternEngineResponsePackage {
        EngineResponse {
            response_action: Success,
            broadcast_action: Some(BroadcastAction::Pinged(payload)),
        }
        .into()
    }

    fn get_state(&mut self, session_id: Option<u64>) -> InternEngineResponseResult {
        match session_id {
            Some(session_id) => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.get_state(&context))
            }
            None => {
                let sessions = self
                    .sessions
                    .get_all()
                    .iter()
                    .map(|s| s.contents.to_sendable(s.id))
                    .collect();
                let players = self
                    .players
                    .get_all()
                    .iter()
                    .map(|p| p.contents.to_sendable(p.id))
                    .collect();
                Ok(SendGlobalState { sessions, players }.into())
            }
        }
    }

    fn add_challenge_set(&mut self, name: String) -> InternEngineResponsePackage {
        if self.challenge_sets.any(|s| s.name == name) {
            Error(AlreadyExists).into()
        } else {
            self.challenge_sets.add(ChallengeSetEntry { name });
            Success.into()
        }
    }

    fn get_challenge_sets(&self) -> InternEngineResponsePackage {
        SendChallengeSets(
            self.challenge_sets
                .get_all()
                .iter()
                .map(|s| s.contents.to_sendable(s.id))
                .collect(),
        )
        .into()
    }

    // this is code for if pictures are not copied into memory. It should be used in some capacity
    // again in the future, but for now it's out of commission.
    //     fn upload_pictures(&mut self, pictures: Vec<Picture>) -> InternEngineResponsePackage {
    //         let db = self.db.to_async();
    //         let picture_task = tokio::spawn(async move {
    //             let mut pictures_added = Vec::new();
    //             for pic in pictures {
    //                 match PictureEntry::ChallengePicture(pic)
    //                     .push_into_async(&db)
    //                     .await
    //                 {
    //                     Ok(doc) => pictures_added.push(doc.header.id),
    //                     Err(err) => {
    //                         eprintln!("Engine: error adding picture to db: {err}");
    //                     }
    //                 }
    //             }
    //             InternEngineCommand::UploadedImages(pictures_added)
    //         });
    //         InternEngineResponse::DelayedLoopback(picture_task).into()
    //     }

    fn upload_player_picture(
        &mut self,
        player_id: u64,
        picture: RawPicture,
    ) -> InternEngineResponseResult {
        let _ = self.players.get(player_id)?;
        Ok(
            InternEngineResponse::DelayedLoopback(tokio::spawn(async move {
                let pfp = tokio::task::block_in_place(|| PictureEntry::new_profile(picture.into()))
                    .map_err(|err| {
                        error!("Engine: couldn't convert picture: {}", err);
                        PictureProblem
                    });
                InternEngineCommand::MadePlayerProfile { player_id, pfp }
            }))
            .into(),
        )
    }

    fn get_thumbnails(&self, ids: Vec<u64>) -> InternEngineResponsePackage {
        Pictures(
            ids.iter()
                .filter_map(|id| {
                    self.pictures.get(*id).ok().and_then(|p| match p.contents {
                        PictureEntry::Profile { thumb, full: _ } => Some(Picture {
                            data: thumb.clone(),
                            is_thumbnail: true,
                            id: *id,
                        }),
                        PictureEntry::ChallengePicture(_) => None,
                    })
                })
                .collect(),
        )
        .into()
    }

    fn get_pictures(&self, ids: Vec<u64>) -> InternEngineResponsePackage {
        Pictures(
            ids.iter()
                .filter_map(|id| {
                    self.pictures.get(*id).ok().map(|p| match p.contents {
                        PictureEntry::ChallengePicture(pic) => Picture {
                            data: pic.clone(),
                            is_thumbnail: false,
                            id: *id,
                        },
                        PictureEntry::Profile { thumb: _, full } => Picture {
                            data: full.clone(),
                            is_thumbnail: false,
                            id: *id,
                        },
                    })
                })
                .collect(),
        )
        .into()
    }

    fn rename_player(&mut self, player_id: u64, new_name: String) -> InternEngineResponseResult {
        self.players.get_mut(player_id)?.contents.name = new_name;
        Ok(Success.into())
    }

    fn set_player_phone_number(
        &mut self,
        player_id: u64,
        phone_number: Option<String>,
    ) -> InternEngineResponseResult {
        self.players.get_mut(player_id)?.contents.phone_number = phone_number;
        Ok(Success.into())
    }

    fn add_sector(&mut self, name: char) -> InternEngineResponseResult {
        if self.sectors.any(|s| s.name == name) {
            Err(AlreadyExists)
        } else {
            self.sectors.add(SectorEntry {
                name,
                neighbours: Vec::new(),
            });
            Ok(Success.into())
        }
    }

    fn add_neighbourhood(&mut self, one: u64, other: u64) -> InternEngineResponseResult {
        if self.sectors.get(one)?.contents.neighbours.contains(&other)
            || self.sectors.get(other)?.contents.neighbours.contains(&one)
        {
            return Err(AlreadyExists);
        }
        self.sectors.get_mut(other)?.contents.neighbours.push(one);
        self.sectors.get_mut(one)?.contents.neighbours.push(other);
        Ok(Success.into())
    }

    fn remove_neighbourhood(&mut self, one: u64, other: u64) -> InternEngineResponseResult {
        let _ = self.sectors.get_mut(one)?; // to check whether one exists
        self.sectors
            .get_mut(other)?
            .contents
            .neighbours
            .retain(|n| n != &one);
        self.sectors
            .get_mut(one)?
            .contents
            .neighbours
            .retain(|n| n != &other);
        Ok(Success.into())
    }

    fn get_sectors(&self) -> InternEngineResponseResult {
        Ok(SendSectors(
            self.sectors
                .get_all()
                .iter()
                .map(|s| s.contents.to_sendable(s.id))
                .collect(),
        )
        .into())
    }

    fn remove_sector(&mut self, sector_id: u64) -> InternEngineResponseResult {
        self.sectors.delete(sector_id)?;
        // this is really fucking inefficient but I don't care because who will ever remove sectors
        loop {
            match self.challenges.find_mut(|c| c.sector.contains(&sector_id)) {
                None => break,
                Some(challenge) => challenge.contents.sector.retain(|s| s != &sector_id),
            }
        }
        loop {
            match self.zones.find_mut(|z| z.sectors.contains(&sector_id)) {
                None => break,
                Some(zone) => zone.contents.sectors.retain(|s| s != &sector_id),
            }
        }
        Ok(Success.into())
    }

    fn set_close_sectors(
        &mut self,
        zone_id: u64,
        sector_ids: Vec<u64>,
    ) -> InternEngineResponseResult {
        // check if sectors actually exists
        for sector_id in &sector_ids {
            let _ = self.sectors.get(*sector_id)?;
        }
        self.zones.get_mut(zone_id)?.contents.sectors = sector_ids;
        Ok(Success.into())
    }

    fn list_past_games(&self) -> InternEngineResponseResult {
        Ok(SendPastGameList(
            self.past_games
                .get_all()
                .iter()
                .map(|pg| pg.contents.to_info(pg.id))
                .collect(),
        )
        .into())
    }

    fn list_past_games_of_player(&self, player_id: u64) -> InternEngineResponseResult {
        let _ = self.players.get(player_id)?;
        Ok(SendPastGameList(
            self.past_games
                .get_all()
                .iter()
                .filter(|pg| {
                    pg.contents
                        .teams
                        .iter()
                        .any(|t| t.players.contains(&player_id))
                })
                .map(|pg| pg.contents.to_info(pg.id))
                .collect(),
        )
        .into())
    }

    fn get_past_game(&self, past_game_id: u64) -> InternEngineResponseResult {
        let past_game = self.past_games.get(past_game_id)?;
        Ok(SendPastGame(
            past_game
                .contents
                .to_sendable(past_game.id, &self.players)?,
        )
        .into())
    }

    fn get_config(&self, session_id: u64) -> InternEngineResponseResult {
        let session = self.sessions.get(session_id)?;
        Ok(SendConfig(Box::from(session.contents.config())).into())
    }

    fn get_config_value(&self, session_id: u64, field: ConfigField) -> InternEngineResponseResult {
        let session = self.sessions.get(session_id)?;
        Ok(SendConfigValue(session.contents.config().value(field)).into())
    }

    fn set_config(&mut self, session_id: u64, config: PartialConfig) -> InternEngineResponseResult {
        let session = self.sessions.get_mut(session_id)?;
        session.contents.config.apply_some(config);
        Ok(Success.into())
    }

    fn set_config_value(
        &mut self,
        session_id: u64,
        value: ConfigValue,
    ) -> InternEngineResponseResult {
        let session = self.sessions.get_mut(session_id)?;
        //session.contents.config()
        todo!()
    }

    fn handle_action(&mut self, action: EngineAction) -> InternEngineResponseResult {
        match action {
            SetConfigValue(session_id, value) => self.set_config_value(session_id, value),
            SetConfig { session_id, config } => self.set_config(session_id, *config),
            GetConfigValue(session_id, field) => self.get_config_value(session_id, field),
            GetConfig(session_id) => self.get_config(session_id),
            GetPastGame(past_game_id) => self.get_past_game(past_game_id),
            ListPastGamesOfPlayer(player_id) => self.list_past_games_of_player(player_id),
            ListPastGames => self.list_past_games(),
            SetCloseSectors {
                zone_id,
                sector_ids,
            } => self.set_close_sectors(zone_id, sector_ids),
            RemoveSector(sector_id) => self.remove_sector(sector_id),
            RemoveNeighbourhood(one, other) => self.remove_neighbourhood(one, other),
            GetSectors => self.get_sectors(),
            AddNeighbourhood(one, other) => self.add_neighbourhood(one, other),
            AddSector(name) => self.add_sector(name),
            SetPlayerPhoneNumber(player_id, phone_number) => {
                self.set_player_phone_number(player_id, phone_number)
            }
            RenamePlayer {
                player_id,
                new_name,
            } => self.rename_player(player_id, new_name),
            GetPictures(ids) => Ok(self.get_pictures(ids)),
            GetThumbnails(ids) => Ok(self.get_thumbnails(ids)),
            UploadPlayerPicture { player_id, picture } => {
                self.upload_player_picture(player_id, picture)
            }
            GetAllZones => self.get_all_zones(),
            AddZone {
                zone,
                num_conn_zones,
                num_connections,
                train_through,
                mongus,
                s_bahn_zone,
                zoneable,
            } => Ok(self.add_zone(
                zone,
                num_conn_zones,
                num_connections,
                train_through,
                mongus,
                s_bahn_zone,
                zoneable,
            )),
            AddMinutesTo {
                from_zone,
                to_zone,
                minutes,
            } => self.add_minutes_to(from_zone, to_zone, minutes),
            GetRawChallenges => Ok(self.get_raw_challenges()),
            SetRawChallenge(challenge) => self.set_raw_challenge(challenge),
            AddRawChallenge(challenge) => Ok(self.add_raw_challenge(challenge)),
            DeleteAllChallengesAndZones => Ok(self.delete_all_challenges()),
            GetPlayerByPassphrase(passphrase) => Ok(self.get_player_by_passphrase(passphrase)),
            AddSession { name, mode } => Ok(self.add_session(name, mode)),
            AddPlayer {
                name,
                discord_id,
                passphrase,
                session,
            } => Ok(self.add_player(name, discord_id, passphrase, session)),
            SetPlayerSession { player, session } => self.set_player_session(player, session),
            SetPlayerName { player, name } => self.set_player_name(player, name),
            SetPlayerPassphrase { player, passphrase } => {
                self.set_player_passphrase(player, passphrase)
            }
            RemovePlayer { player } => self.remove_player(player),
            Ping(payload) => Ok(self.ping(payload)),
            GetState(session_id) => self.get_state(session_id),
            AddChallengeSet(name) => Ok(self.add_challenge_set(name)),
            GetChallengeSets => Ok(self.get_challenge_sets()),
            Start(session_id) => {
                let (mut context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.start(&mut context))
            }
            Stop(session_id) => {
                let (mut context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.stop(&mut context))
            }
            Catch {
                session_id,
                catcher,
                caught,
                period_id,
            } => {
                let (mut context, session) = self.get_contexed_session(session_id)?;
                Ok(session
                    .contents
                    .catch(catcher, caught, period_id, &mut context))
            }
            Complete {
                session_id,
                completer,
                completed,
                period_id,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session
                    .contents
                    .complete(completer, completed, period_id, &context))
            }
            SendLocation {
                session_id,
                player,
                location,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                session.contents.send_location(player, location, context)
            }
            AddTeam {
                session_id,
                name,
                discord_channel,
                colour,
            } => {
                let session = self.sessions.get_mut(session_id)?;
                Ok(session.contents.add_team(name, discord_channel, colour))
            }
            AssignPlayerToTeam {
                session_id,
                player,
                team,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                session
                    .contents
                    .assign_player_to_team(player, team, context)
            }
            MakeTeamRunner {
                session_id,
                team_id,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.make_team_runner(team_id, &context))
            }
            MakeTeamCatcher {
                session_id,
                team_id,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.make_team_catcher(team_id, &context))
            }
            GenerateTeamChallenges {
                session_id,
                team_id,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.generate_team_challenges(team_id, &context))
            }
            AddChallengeToTeam {
                session_id,
                team,
                challenge,
            } => {
                let session = self.sessions.get_mut(session_id)?;
                Ok(session.contents.add_challenge_to_team(team, challenge))
            }
            RenameTeam {
                session_id,
                team,
                new_name,
            } => {
                let session = self.sessions.get_mut(session_id)?;
                Ok(session.contents.rename_team(team, new_name))
            }
            GetEvents(session_id) => {
                let session = self.sessions.get(session_id)?;
                Ok(session.contents.get_events())
            }
            UploadTeamPicture {
                session_id,
                team_id,
                picture,
            } => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session
                    .contents
                    .upload_team_picture(team_id, picture, context))
            }
            UploadPeriodPictures {
                session_id,
                pictures,
                team,
                period,
            } => {
                trace!(
                    "received {} period pictures for period {} of team {} of session {}",
                    pictures.len(),
                    period,
                    team,
                    session_id
                );
                let (context, session) = self.get_contexed_session(session_id)?;
                session
                    .contents
                    .upload_period_pictures(team, period, pictures, context)
            }
            GetLocations(session_id) => {
                let (context, session) = self.get_contexed_session(session_id)?;
                Ok(session.contents.send_locations(context))
            }
            GetPastLocations {
                session_id,
                team_id,
                of_past_seconds,
            } => {
                let session = self.sessions.get(session_id)?;
                Ok(session
                    .contents
                    .send_past_locations(team_id, of_past_seconds))
            }
            GetGameConfig(session_id) => {
                let session = self.sessions.get(session_id)?;
                Ok(session.contents.send_game_config())
            }
            SetGameConfig { session_id, config } => {
                let session = self.sessions.get_mut(session_id)?;
                Ok(session.contents.set_game_config(config))
            }
            RemoveTeam {
                session_id,
                team_id,
            } => {
                let session = self.sessions.get_mut(session_id)?;
                session.contents.remove_team(team_id)
            }
        }
    }
}
