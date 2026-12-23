use crate::{DBEntry, DBMirror, SectorEntry, SessionContext, ZoneEntry};
use bonsaidb::core::{
    document::{CollectionDocument, Emit},
    schema::{
        Collection, CollectionMapReduce, ReduceResult, View, ViewMapResult, ViewMappedValue,
        ViewSchema,
    },
};
use chrono::Datelike;
use libtruinlag::*;
use log::{error, trace, warn};
use rand::prelude::*;
use rand::rng;
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The representation of a challenge set inside the db
#[derive(Debug, Clone, Collection, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[collection(name = "challenge set")]
pub struct ChallengeSetEntry {
    pub name: String,
}

impl ChallengeSetEntry {
    /// Converts the engine-internal `ChallengeSetEntry` type into a sendable truinlag
    /// `ChallengeSet` type
    pub fn to_sendable(&self, id: u64) -> ChallengeSet {
        ChallengeSet {
            name: self.name.clone(),
            id,
        }
    }
}

/// The representation of a raw challenge inside the db. Conforms roughly to the challenge data
/// layout presented in UC4
#[derive(Debug, Clone, Collection, Serialize, Deserialize)]
#[collection(name = "challenge", views = [UnspecificChallengeEntries, SpecificChallengeEntries, GoodChallengeEntries])]
pub struct ChallengeEntry {
    pub kind: ChallengeType,
    pub sets: Vec<u64>,
    pub status: ChallengeStatus,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Information about whether the challenge location is randomised during challenge generation
    pub random_place: Option<RandomPlaceType>,
    /// Applicable to challenges of types `Kaff` and `ZKaff`. The name of the transit station the
    /// challenge corresponds to.
    pub place: Option<String>,
    pub comment: String,
    pub kaffskala: Option<u8>,
    pub grade: Option<u8>,
    /// The ids of the zones in which the challenge can be completed
    pub zone: Vec<u64>,
    #[serde(default)]
    pub sector: Vec<u64>,
    pub bias_sat: f32,
    pub bias_sun: f32,
    pub walking_time: u8,
    pub stationary_time: u8,
    pub additional_points: i16,
    pub repetitions: std::ops::Range<u16>,
    pub points_per_rep: i16,
    pub station_distance: u16,
    pub time_to_hb: u8,
    pub departures: u8,
    pub dead_end: bool,
    pub no_disembark: bool,
    pub fixed: bool,
    pub in_perimeter_override: Option<bool>,
    #[serde(default)]
    pub translated_titles: HashMap<String, String>,
    #[serde(default)]
    pub translated_descriptions: HashMap<String, String>,
    pub action: Option<ChallengeActionEntry>,
    pub last_edit: chrono::DateTime<chrono::Local>,
}

impl ChallengeEntry {
    /// Calculates the distance to a challenge from a provided zone
    pub fn distance(&self, from: &DBEntry<ZoneEntry>) -> u64 {
        match self.closest_zone(from) {
            Some(zone) => *from.contents.minutes_to.get(&zone).unwrap_or(&0),
            None => 0,
        }
    }

    /// Selects the zone from the challenge's zones that is the closest from a provided zone and
    /// returns its id.
    pub fn closest_zone(&self, from: &DBEntry<ZoneEntry>) -> Option<u64> {
        self.zone
            .iter()
            .filter(|z| {
                if from.contents.minutes_to.contains_key(z) {
                    true
                } else {
                    error!(
                        "Engine: error while calculating distance to zone: \
                        zone {} (id: {}) doesn't have a distance \
                        to the zone with id {}, ignoring zone",
                        from.contents.zone, from.id, z
                    );
                    false
                }
            })
            .min_by_key(|z| from.contents.minutes_to.get(z).unwrap())
            .cloned()
    }

    /// Converts the engine-internal `ChallengeEntry` type into a sendable truinlag `RawChallenge` type
    pub fn to_sendable(
        &self,
        id: u64,
        challenge_sets: &[DBEntry<ChallengeSetEntry>],
        zone_entries: &[DBEntry<ZoneEntry>],
        sector_entries: &DBMirror<SectorEntry>,
    ) -> Result<RawChallenge, commands::Error> {
        Ok(RawChallenge {
            kind: self.kind,
            sets: {
                let mut sets = Vec::new();
                for s in self.sets.clone() {
                    sets.push({
                        let set = challenge_sets.iter().find(|c| c.id == s).ok_or_else(|| {
                            error!("Couldn't find ChallengeSet with id {} in db while making challenge with id {} sendable, maybe it was improperly removed?", s, id);
                            commands::Error::InternalError})?; set.contents.to_sendable(set.id)});
                }
                sets
            },
            status: self.status,
            title: self.title.clone(),
            description: self.description.clone(),
            random_place: self.random_place,
            place: self.place.clone(),
            comment: self.comment.clone(),
            kaffskala: self.kaffskala,
            grade: self.grade,
            zone: {
                let mut zones = Vec::new();
                for s in self.zone.clone() {
                    zones.push({
                        let zone = zone_entries.iter().find(|z| z.id == s).ok_or_else(|| {
                            error!("Couldn't find zone with id {} in db, maybe it was improperly removed?", s);
                            commands::Error::InternalError})?; zone.contents.to_sendable(zone.id, sector_entries)?});
                }
                zones
            },
            sectors: {
                let mut sectors = Vec::new();
                for s in self.sector.clone() {
                    sectors.push({
                        let sectorss = sector_entries.get_all();
                        let sector = sectorss.iter().find(|ss| ss.id == s).ok_or_else(|| {
                            error!("Couldn't find sector with id {} in db, maybe it was improperly removed?", s);
                            commands::Error::InternalError})?; sector.contents.to_sendable(sector.id)});
                }
                sectors
            },
            bias_sat: self.bias_sat,
            bias_sun: self.bias_sun,
            walking_time: self.walking_time,
            stationary_time: self.stationary_time,
            additional_points: self.additional_points,
            repetitions: self.repetitions.clone(),
            points_per_rep: self.points_per_rep,
            station_distance: self.station_distance,
            time_to_hb: self.time_to_hb,
            departures: self.departures,
            dead_end: self.dead_end,
            no_disembark: self.no_disembark,
            fixed: self.fixed,
            in_perimeter_override: self.in_perimeter_override,
            action: self.action.clone(),
            translated_titles: self.translated_titles.clone(),
            translated_descriptions: self.translated_descriptions.clone(),
            last_edit: self.last_edit,
            id: Some(id),
        })
    }

    /// Generates points for and returns an open challenge
    #[allow(clippy::too_many_arguments)]
    pub fn challenge(
        &self,
        zone_zoneables: bool,
        centre_zone: DBEntry<ZoneEntry>,
        current_zone: DBEntry<ZoneEntry>,
        // These zones may include zones that are not zoneable. This function will sort them out.
        allowed_zones: Option<Vec<u64>>,
        id: u64,
        points_to_top: Option<u64>,
        context: &SessionContext,
    ) -> InOpenChallenge {
        use ChallengeType::*;
        let zone_db = context.engine_context.zone_db;
        let config = &context.config;

        // calculate and select zone:
        // the zone is specified in Kaff and Ortsspezifisch challenges, and in ZKaff the zone is
        // always the centre (110). Zoneable challenges can be assigned a random zone and there are
        // challenges with a random place, where a random zone is selected as well. A specialty of
        // Ortsspezifisch challenges is that they can have multiple zones. The closest is selected.
        if zone_db.is_empty() {
            error!(
                "Engine: there are no zones in the database, \
                pointcalc will not work as expected"
            );
        }
        let needs_zone = self.random_place.is_some()
            || matches!(self.kind, Ortsspezifisch | Kaff | ZKaff)
            || (matches!(self.kind, Zoneable) && zone_zoneables);
        let zone = match self.random_place {
            Some(place_type) => {
                let all_zones = zone_db
                    .get_all()
                    .into_iter()
                    .filter(|z| z.contents.zoneable);
                match place_type {
                    RandomPlaceType::Zone => all_zones
                        .filter(|z| match &allowed_zones {
                            None => true,
                            Some(allowed) => allowed.contains(&z.id),
                        })
                        .choose(&mut rng()),
                    RandomPlaceType::SBahnZone => all_zones
                        .filter(|z| z.contents.s_bahn_zone)
                        .filter(|z| match &allowed_zones {
                            None => true,
                            Some(allowed) => allowed.contains(&z.id),
                        })
                        .choose(&mut rng()),
                }
            }
            None => match self.kind {
                Kaff => match self.zone.first() {
                    Some(id) => zone_db.get(*id).ok(),
                    None => {
                        error!("challenge with id {id} has invalid zone");
                        None
                    }
                },
                Ortsspezifisch => match self.closest_zone(&current_zone) {
                    None => {
                        error!("challenge with id {id} has invalid zones");
                        None
                    }
                    Some(zid) => zone_db.get(zid).ok(),
                },
                ZKaff => Some(centre_zone.clone()),
                Zoneable => {
                    if zone_zoneables {
                        zone_db
                            .get_all()
                            .into_iter()
                            .filter(|z| z.contents.zoneable)
                            .filter(|z| match &allowed_zones {
                                None => true,
                                Some(allowed) => allowed.contains(&z.id),
                            })
                            .choose(&mut rng())
                    } else {
                        None
                    }
                }
                _ => None,
            },
        };
        if needs_zone && zone.is_none() {
            error!(
                "something went wrong selecting zone for challenge with id {id}, \
                omitting zone for pointcalc"
            )
        }

        // point calculation
        trace!("=== pointcalc for challenge {id} ===");
        let mut points = 0_i64;
        points += self.additional_points as i64;
        trace!(
            "adding additional points {} => {}",
            self.additional_points, points
        );
        if let Some(kaffskala) = self.kaffskala {
            points += kaffskala as i64 * config.points_per_kaffness as i64;
            trace!("adding kaffskala points => {points}");
        }
        if let Some(grade) = self.grade {
            points += grade as i64 * config.points_per_grade as i64;
            trace!("adding grade points => {points}");
        }
        points += self.walking_time as i64 * config.points_per_walking_minute as i64;
        trace!("adding walking time => {points}");
        points += self.stationary_time as i64 * config.points_per_stationary_minute as i64;
        trace!("adding stationary time => {points}");
        let reps = self.repetitions.clone().choose(&mut rng()).unwrap_or(0);
        points += reps as i64 * self.points_per_rep as i64;
        trace!("adding repetition points => {points}");
        // zkaff / zoneable points
        match (self.kind, zone_zoneables) {
            (ZKaff, _) => {
                if self.dead_end {
                    points += config.zkaff_points_for_dead_end as i64;
                    trace!("adding dead end => {points}");
                }
                points +=
                    self.station_distance as i64 / config.zkaff_station_distance_divisor as i64;
                trace!("adding station distance => {points}");
                points += self.time_to_hb as i64 * config.zkaff_points_per_minute_to_hb as i64;
                trace!("adding time to hb => {points}");
                points += ((config.zkaff_departures_base
                    - (self.departures as f32).powf(config.zkaff_departures_exponent))
                    * config.zkaff_departures_multiplier) as i64;
                trace!("adding departures points => {points}")
            }
            (Zoneable, true) => {
                points += config.points_for_zoneable as i64;
                trace!("adding points for zoned zoneable => {points}")
            }
            _ => (),
        }
        // bias points
        match chrono::Local::now().date_naive().weekday() {
            chrono::Weekday::Sat => points = (points as f32 * self.bias_sat) as i64,
            chrono::Weekday::Sun => points = (points as f32 * self.bias_sun) as i64,
            _ => (),
        }
        // zone / distance points
        if let Some(z) = &zone {
            points += z.contents.zonic_kaffness(config) as i64;
            trace!("adding zonic kaffness => {points}");
            points += (config.travel_minutes_multiplier
                * ((*current_zone
                    .contents
                    .minutes_to
                    .get(&z.id)
                    .unwrap_or_else(|| {
                        error!(
                            "Engine: Zone {} has no distance to zone {}, \
                            skipping distance calculation",
                            current_zone.id, z.id
                        );
                        &0
                    }) as f32)
                    .powf(config.travel_minutes_exponent))) as i64;
            trace!("adding travel time => {points}");
        }
        trace!("adding points bias => {points}");
        // underdog points
        if let Some(p) = points_to_top {
            let p = p as i64 - config.underdog_starting_difference as i64;
            if p.is_positive() {
                points = (points as f32
                    * (1.0 + (p as f32 * config.underdog_multiplyer_per_1000 * 0.001)))
                    as i64;
            }
        }
        trace!("adding underdog points => {points}");
        // wiggle / fixed
        points += Normal::new(0_f64, points as f64 * config.relative_standard_deviation)
            .expect("this cannot fail, since both μ and σ must have real values")
            .sample(&mut rng())
            .round() as i64;
        trace!("wiggling points => {points}");
        if self.fixed {
            let fixed_points =
                self.additional_points as i64 + self.points_per_rep as i64 * reps as i64;
            trace!("fixed points are {fixed_points}");
            // if the regularly calculated points are way larger than the fixed points, use the
            // regular points instead
            if !fixed_points as f32 * config.fixed_cutoff_mult <= (points - fixed_points) as f32 {
                points = fixed_points
            } else {
                // the regular points shouldn't include the fixed points, since the fixed points
                // are intended to represent the value of the challenge as a whole.
                points -= fixed_points;
                error!(
                    "Engine: challenge {} (id: {}) \
                    granted {} normal points but only {} fixed points, \
                    using normal points instead (total: {}).",
                    self.title
                        .clone()
                        .or(self.place.clone())
                        .unwrap_or("[no title]".into()),
                    id,
                    points,
                    fixed_points,
                    points - fixed_points,
                )
            }
            trace!("applying fixed points => {points}");
        }
        trace!("--- total calculated points are {points} ---");

        // generating title and description. These may be automatically generated based on the
        // place name.
        type Map = HashMap<String, String>;
        // Helper functions to make the match expressions below more readable.
        // They are closures so that they can capture values.
        let translation_insert =
            |context: &str, vals: Vec<(&str, String)>, ignore_collision: bool| -> Map {
                let mut map = HashMap::new();
                for (key, value) in vals {
                    if !ignore_collision && let Some(translated) = map.insert(key.into(), value) {
                        // prints error if key is already present, i.e. there's a translation but no
                        // original title override
                        error!(
                            "Wrong translation in challenge {} ({}),\
                        translated {} {} exists ({}), but {} does not.",
                            id,
                            self.place
                                .clone()
                                .or(self.title.clone())
                                .unwrap_or("invalid".into()),
                            key,
                            context,
                            translated,
                            context
                        )
                    }
                }
                map
            };
        let insert_zkaff_title_translations = |place_name: String| -> Map {
            translation_insert(
                "title",
                vec![
                    ("de_ch", format!("Zürichdrift nach {place_name}")),
                    ("en_uk", format!("Zurich Drift to {place_name}")),
                    ("fr_ch", format!("Drift zurichois vers {place_name}")),
                ],
                true,
            )
        };
        let insert_kaff_title_translations = |place_name: String| -> Map {
            translation_insert(
                "title",
                vec![
                    ("de_ch", format!("Ausflug nach {place_name}")),
                    ("en_uk", format!("Trip to {place_name}")),
                    ("fr_ch", format!("Excursion à {place_name}")),
                ],
                true,
            )
        };
        let insert_zkaff_desc_translations = |place_name: String| -> Map {
            translation_insert(
                "description",
                vec![
                    ("de_ch", format!("Geht zur Station {place_name} in Zürich.")),
                    ("en_uk", format!("Go to the stop {place_name} in Zürich.")),
                    ("fr_ch", format!("Allez à l'arrêt {place_name} à Zurich.")),
                ],
                false,
            )
        };
        let insert_kaff_desc_translations = |place_name: String| -> Map {
            translation_insert(
                "description",
                vec![
                    ("de_ch", format!("Geht nach {place_name}.")),
                    ("en_uk", format!("Go to {place_name}.")),
                    ("fr_ch", format!("Allez à {place_name}.")),
                ],
                false,
            )
        };
        fn merge_maps(low_prio: Map, high_prio: Map) -> Map {
            low_prio.into_iter().chain(high_prio).collect()
        }
        // Generate title and description based on challenge kind, override and place name.
        // The logic for title and description are subtly different.
        let (mut title, mut translated_titles) =
            match (self.title.clone(), self.kind, self.place.clone()) {
                (Some(title_override), Kaff, Some(place_name)) => (
                    title_override,
                    merge_maps(
                        insert_kaff_title_translations(place_name),
                        self.translated_titles.clone(),
                    ),
                ),
                (Some(title_override), ZKaff, Some(place_name)) => (
                    title_override,
                    merge_maps(
                        insert_zkaff_title_translations(place_name),
                        self.translated_titles.clone(),
                    ),
                ),
                (None, ZKaff, Some(place_name)) => (
                    format!("Züridrift nach {place_name}"),
                    insert_zkaff_title_translations(place_name),
                ),
                (None, Kaff, Some(place_name)) => (
                    format!("Usflug uf {place_name}"),
                    insert_kaff_title_translations(place_name),
                ),
                (Some(title_override), _, None) => (title_override, self.translated_titles.clone()),
                (Some(title_override), _, Some(_)) => {
                    warn!(
                        "Challenge {} ({}) has a place name, but is not kaff or zkaff",
                        id, title_override
                    );
                    (title_override, self.translated_titles.clone())
                }
                (None, _, Some(place)) => {
                    error!(
                        "Challenge {} (place: {}) has no title and is \
                    not kaff or zkaff, using kaff-like title",
                        id, place
                    );
                    (
                        format!("Usflug uf {place}"),
                        insert_kaff_title_translations(place),
                    )
                }
                (None, _, None) => {
                    error!(
                        "Challenge {} has no title and no place, using default title",
                        id
                    );
                    (config.default_challenge_title.clone(), HashMap::new())
                }
            };
        let (mut description, mut translated_descriptions) =
            match (self.description.clone(), self.kind, self.place.clone()) {
                (Some(desc), Kaff, Some(_)) | (Some(desc), ZKaff, Some(_)) => {
                    (desc, self.translated_descriptions.clone())
                }
                (None, ZKaff, Some(place_name)) => (
                    format!("Gönd zu de Station {place_name} in Züri."),
                    insert_zkaff_desc_translations(place_name),
                ),
                (None, Kaff, Some(place_name)) => (
                    format!("Gönd nach {place_name}."),
                    insert_kaff_desc_translations(place_name),
                ),
                (Some(desc), _, None) => (desc, self.translated_descriptions.clone()),
                (Some(desc), _, Some(_)) => {
                    warn!(
                        "Challenge {} ({}) has a place name, but is not kaff or zkaff",
                        id, desc
                    );
                    (desc, self.translated_descriptions.clone())
                }
                (None, _, Some(place_name)) => {
                    error!(
                        "Challenge {} (place: {}) has no description and is \
                    not kaff or zkaff, using kaff-like description",
                        id, place_name
                    );
                    (
                        format!("Züridrift nach {place_name}"),
                        insert_zkaff_desc_translations(place_name),
                    )
                }
                (None, _, None) => {
                    error!(
                        "Challenge {} has no description and no place, using default description",
                        id
                    );
                    (config.default_challenge_description.clone(), HashMap::new())
                }
            };
        if self.no_disembark {
            title = format!("🛤️ {}", title);
            for val in translated_titles.values_mut() {
                *val = format!("🛤️ {}", val);
            }
        }
        if let Some(z) = &zone {
            if matches!(self.kind, Zoneable) && zone_zoneables {
                description.push_str(
                    format!(
                        " ⚠️ Damit ihr Pünkt überchömed, mached das i de Zone {}.",
                        z.contents.zone
                    )
                    .as_str(),
                );
                if let Some(val) = translated_descriptions.get_mut("de_ch") {
                    val.push_str(
                        format!(
                            " ⚠️ Damit ihr Punkte kriegt, macht das in der Zone {}.",
                            z.contents.zone
                        )
                        .as_str(),
                    );
                }
                if let Some(val) = translated_descriptions.get_mut("en_gb") {
                    val.push_str(
                        format!(
                            " ⚠️ For you to receive points, do that in the transit zone {}.",
                            z.contents.zone
                        )
                        .as_str(),
                    );
                }
                if let Some(val) = translated_descriptions.get_mut("fr_ch") {
                    val.push_str(
                        format!(
                            " ⚠️ Pour gagner des points, faites ça dans la zone {}.",
                            z.contents.zone
                        )
                        .as_str(),
                    );
                }
            }
            title = title.replace("%z", format!("{}", z.contents.zone).as_str());
            title = title.replace("%s", format!("{}", z.contents.zone).as_str());
            for val in translated_titles.values_mut() {
                *val = val.replace("%z", format!("{}", z.contents.zone).as_str());
                *val = val.replace("%s", format!("{}", z.contents.zone).as_str());
            }
            description = description.replace("%z", format!("{}", z.contents.zone).as_str());
            description = description.replace("%s", format!("{}", z.contents.zone).as_str());
            for val in translated_descriptions.values_mut() {
                *val = val.replace("%z", format!("{}", z.contents.zone).as_str());
                *val = val.replace("%s", format!("{}", z.contents.zone).as_str());
            }
        }
        title = title.replace("%r", format!("{}", reps).as_str());
        for val in translated_titles.values_mut() {
            *val = val.replace("%r", format!("{}", reps).as_str());
        }
        description = description.replace("%r", format!("{}", reps).as_str());
        for val in translated_descriptions.values_mut() {
            *val = val.replace("%r", format!("{}", reps).as_str());
        }

        // generating challenge action
        let mut action = None;
        if let Some(action_entry) = &self.action {
            action = Some(match action_entry {
                ChallengeActionEntry::Trap {
                    stuck_minutes: min,
                    catcher_message,
                } => ChallengeAction::Trap {
                    completable_after: chrono::Local::now()
                        + chrono::Duration::minutes(min.unwrap_or(reps as u64) as i64),
                    catcher_message: catcher_message.clone(),
                },
                ChallengeActionEntry::UncompletableMinutes(minutes) => {
                    ChallengeAction::UncompletableMinutes(
                        chrono::Local::now()
                            + chrono::Duration::minutes(minutes.unwrap_or(reps as u64) as i64),
                    )
                }
            });
        }

        InOpenChallenge {
            title,
            description,
            points: points as u64,
            action,
            zone: zone.map(|z| z.id),
            sector: self.sector.first().cloned(), // just take the first, don't see better option rn
            translated_titles,
            translated_descriptions,
            id,
        }
    }
}

impl From<InputChallenge> for ChallengeEntry {
    fn from(v: InputChallenge) -> Self {
        ChallengeEntry {
            kind: v.kind,
            sets: v.sets,
            status: v.status,
            title: v.title,
            description: v.description,
            random_place: v.random_place,
            place: v.place,
            comment: v.comment,
            kaffskala: v.kaffskala,
            grade: v.grade,
            zone: v.zone,
            sector: v.sectors,
            bias_sat: v.bias_sat,
            bias_sun: v.bias_sun,
            walking_time: v.walking_time,
            stationary_time: v.stationary_time,
            additional_points: v.additional_points,
            repetitions: v.repetitions,
            points_per_rep: v.points_per_rep,
            station_distance: v.station_distance,
            time_to_hb: v.time_to_hb,
            departures: v.departures,
            dead_end: v.dead_end,
            no_disembark: v.no_disembark,
            fixed: v.fixed,
            in_perimeter_override: v.in_perimeter_override,
            translated_titles: v.translated_titles,
            translated_descriptions: v.translated_descriptions,
            action: v.action,
            last_edit: chrono::Local::now(),
        }
    }
}

/// A view that is never actually used anywhere but it's still here... TODO: remove this?
#[derive(Debug, Clone, View, ViewSchema)]
#[view(collection = ChallengeEntry, key = bool, value = u64, name = "unspecific")]
struct UnspecificChallengeEntries;

impl CollectionMapReduce for UnspecificChallengeEntries {
    fn map<'doc>(
        &self,
        document: CollectionDocument<ChallengeEntry>,
    ) -> ViewMapResult<'doc, Self::View> {
        document.header.emit_key_and_value(
            match document.contents.kind {
                ChallengeType::Kaff => false,
                ChallengeType::Zoneable => true,
                ChallengeType::Unspezifisch => true,
                ChallengeType::Ortsspezifisch => false,
                ChallengeType::Regionsspezifisch => true,
                ChallengeType::ZKaff => false,
            } && document.contents.status == ChallengeStatus::Approved,
            1,
        )
    }

    fn reduce(
        &self,
        mappings: &[ViewMappedValue<Self>],
        _rereduce: bool,
    ) -> ReduceResult<Self::View> {
        Ok(mappings.iter().map(|m| m.value).sum())
    }
}

/// A view that is never actually used anywhere but it's still here... TODO: remove this?
#[derive(Debug, Clone, View, ViewSchema)]
#[view(collection = ChallengeEntry, key = bool, value = u64, name = "good")]
struct GoodChallengeEntries;

impl CollectionMapReduce for GoodChallengeEntries {
    fn map<'doc>(
        &self,
        document: CollectionDocument<ChallengeEntry>,
    ) -> ViewMapResult<'doc, Self::View> {
        document
            .header
            .emit_key_and_value(document.contents.status == ChallengeStatus::Approved, 1)
    }

    fn reduce(
        &self,
        mappings: &[ViewMappedValue<Self>],
        _rereduce: bool,
    ) -> ReduceResult<Self::View> {
        Ok(mappings.iter().map(|m| m.value).sum())
    }
}

/// A view that is never actually used anywhere but it's still here... TODO: remove this?
#[derive(Debug, Clone, View, ViewSchema)]
#[view(collection = ChallengeEntry, key = bool, value = u64, name = "specific")]
struct SpecificChallengeEntries;

impl CollectionMapReduce for SpecificChallengeEntries {
    fn map<'doc>(
        &self,
        document: CollectionDocument<ChallengeEntry>,
    ) -> ViewMapResult<'doc, Self::View> {
        document.header.emit_key_and_value(
            match document.contents.kind {
                ChallengeType::Kaff => true,
                ChallengeType::Zoneable => true,
                ChallengeType::Unspezifisch => false,
                ChallengeType::Ortsspezifisch => true,
                ChallengeType::Regionsspezifisch => false,
                ChallengeType::ZKaff => false,
            } && document.contents.status == ChallengeStatus::Approved,
            1,
        )
    }

    fn reduce(
        &self,
        mappings: &[ViewMappedValue<Self>],
        _rereduce: bool,
    ) -> ReduceResult<Self::View> {
        Ok(mappings.iter().map(|m| m.value).sum())
    }
}

/// The representation of an open challenge inside the db
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InOpenChallenge {
    pub id: u64,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub translated_titles: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub translated_descriptions: std::collections::HashMap<String, String>,
    pub points: u64,
    pub action: Option<ChallengeAction>,
    pub zone: Option<u64>, // id for ZoneEntry collection in db
    pub sector: Option<u64>,
}

impl InOpenChallenge {
    /// Determines whether the challenge can be completed
    #[allow(dead_code)]
    pub fn completable(&self) -> bool {
        match &self.action {
            None => true,
            Some(action) => match action {
                ChallengeAction::UncompletableMinutes(t) => &chrono::Local::now() > t,
                ChallengeAction::Trap {
                    completable_after: t,
                    catcher_message: _,
                } => &chrono::Local::now() > t,
            },
        }
    }

    /// Converts the engine-internal `InOpenChallenge` type into a sendable truinlag `Challenge` type
    pub fn to_sendable(&self) -> libtruinlag::Challenge {
        libtruinlag::Challenge {
            title: self.title.clone(),
            points: self.points,
            description: self.description.clone(),
            translated_titles: self.translated_titles.clone(),
            translated_descriptions: self.translated_descriptions.clone(),
            id: self.id,
        }
    }
}

impl PartialEq for InOpenChallenge {
    fn eq(&self, other: &InOpenChallenge) -> bool {
        self.title == other.title
    }
}

/// A special quirk a challenge may have
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChallengeAction {
    UncompletableMinutes(chrono::DateTime<chrono::Local>),
    Trap {
        completable_after: chrono::DateTime<chrono::Local>,
        catcher_message: Option<String>,
    },
}
