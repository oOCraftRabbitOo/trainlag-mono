use std::{collections::HashMap, rc::Rc};

use crate::{InternEngineCommand, SessionContext, TimerHook, runtime::RuntimeRequest};

use super::{
    Config, DBEntry,
    challenge::{ChallengeEntry, InOpenChallenge},
};
use chrono::{self, Duration as Dur, Timelike};
use geo::Distance;
use libtruinlag::{commands::Error, *};
use log::{error, trace, warn};
use rand::{prelude::*, random_range, rng};
use serde::{Deserialize, Serialize};

/// The representation of a team in a running or future game in the db
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamEntry {
    pub name: String,
    #[serde(default)]
    pub picture: Option<u64>,
    pub players: Vec<u64>,
    #[serde(default)]
    pub player_location_counts: HashMap<u64, (u32, u32)>,
    pub discord_channel: Option<u64>,
    pub role: TeamRole,
    pub colour: Colour,
    pub points: u64,
    pub bounty: u64,
    #[serde(default)]
    pub current_zone_id: u64,
    #[serde(default)]
    pub current_sector_id: Option<u64>, // should only be Some after completing a challenge in Zürich
    pub current_location: Option<DetailedLocation>,
    pub locations: Vec<MinimalLocation>,
    #[serde(default)]
    pub location_sending_player: Option<u64>,
    pub challenges: Vec<InOpenChallenge>,
    pub periods: Vec<Period>,
    #[serde(default)]
    pub grace_period_end: Option<TimerHook>,
}

/// The representation of a thing that a team did in a running game in the db
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Period {
    #[serde(default)]
    pub pictures: Vec<u64>,
    pub context: PeriodContext,
    pub location_start_index: usize,
    pub location_end_index: usize,
    pub end_time: chrono::NaiveTime,
}

/// Context for what a team did in a period
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PeriodContext {
    Trophy {
        trophies: u64,     // the number of trophies bought at the end of the period
        points_spent: u64, // the amount of points spent on the trophies
    },
    Caught {
        catcher_team: usize, // the id of the team that was the catcher
        bounty: u64,         // the bounty handed over to said team
        #[serde(default)]
        not_completed: Vec<Challenge>, // the challenges the caught team couldn't finish
        #[serde(default)]
        catcher_period_id: usize, // allows finding the opposing catcher period
    },
    Catcher {
        caught_team: usize, // the id of the team that was caught
        bounty: u64,        // the bounty collected from said team
        #[serde(default)]
        caught_period_id: usize, // allows finding the opposing caught period
    },
    CompletedChallenge {
        title: String,       // the title of the completed challenge
        description: String, // the description of the completed challenge
        #[serde(default)]
        translated_titles: HashMap<String, String>,
        #[serde(default)]
        translated_descriptions: HashMap<String, String>,
        zone: Option<u64>, // the zone of the completed challenge
        points: u64,       // the points earned by completing the challenge
        id: u64,
        #[serde(default)]
        not_completed: Vec<Challenge>,
    },
}

// this is implemented to be able to sort periods by end time
impl PartialEq for Period {
    fn eq(&self, other: &Self) -> bool {
        self.end_time.eq(&other.end_time)
    }
}

// this is implemented to be able to sort periods by end time
impl Eq for Period {}

// this is implemented to be able to sort periods by end time
impl PartialOrd for Period {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

// this is implemented to be able to sort periods by end time
impl Ord for Period {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.end_time.cmp(&other.end_time)
    }
}

impl TeamEntry {
    pub fn new(
        name: String,
        players: Vec<u64>,
        discord_channel: Option<u64>,
        colour: Colour,
        config: Config,
    ) -> Self {
        TeamEntry {
            name,
            picture: None,
            players,
            player_location_counts: HashMap::new(),
            discord_channel,
            colour,
            challenges: Vec::with_capacity(config.num_challenges as usize),
            role: TeamRole::Runner,
            points: 0,
            bounty: 0,
            current_location: None,
            locations: Vec::new(),
            location_sending_player: None,
            periods: Vec::new(),
            current_zone_id: config.start_zone,
            current_sector_id: None,
            grace_period_end: None,
        }
    }

    /// Converts the engine-internal `TeamEntry` type into a sendable truinlag `Team` type
    pub fn to_sendable(&self, index: usize, context: &SessionContext) -> libtruinlag::Team {
        libtruinlag::Team {
            colour: self.colour,
            role: self.role,
            name: self.name.clone(),
            picture_id: self.picture,
            id: index,
            bounty: self.bounty,
            points: self.points,
            players: self
                .players
                .iter()
                .map(|p| {
                    context
                        .engine_context
                        .player_db
                        .get(*p)
                        .expect("PlayerEntry not found in db while making team sendable")
                        .contents
                        .to_sendable(*p)
                })
                .collect(),
            challenges: self.challenges.iter().map(|c| c.to_sendable()).collect(),
            completed_challenges: self
                .periods
                .iter()
                .filter_map(|p| match &p.context {
                    PeriodContext::CompletedChallenge {
                        title,
                        description,
                        translated_titles,
                        translated_descriptions,
                        points,
                        id,
                        zone: _,
                        not_completed,
                    } => Some(CompletedChallenge {
                        title: title.clone(),
                        description: description.clone(),
                        translated_titles: translated_titles.clone(),
                        translated_descriptions: translated_descriptions.clone(),
                        points: *points,
                        time: p.end_time.num_seconds_from_midnight(),
                        picture_ids: p.pictures.clone(),
                        not_completed: not_completed.clone(),
                        id: *id,
                    }),
                    _ => None,
                })
                .collect(),
            location: self.current_location.clone(),
            grace_period_end: self
                .grace_period_end
                .clone()
                .map(|hook| hook.end_time.timestamp()),
            period_id: self.period_id(),
        }
    }

    pub fn period_id(&self) -> usize {
        self.periods.len()
    }

    pub fn add_location(
        &mut self,
        location: DetailedLocation,
        by_player: u64,
    ) -> Option<DetailedLocation> {
        let (total_count, accepted_count) = self
            .player_location_counts
            .get(&by_player)
            .cloned()
            .unwrap_or((0, 0));
        self.player_location_counts
            .insert(by_player, (total_count + 1, accepted_count));
        match self.current_location.clone() {
            None => Some(self.definitely_add_location(location, by_player)),
            Some(old_location) => {
                let time_since_last_location = location.timestamp - old_location.timestamp;
                if location.accuracy < 20
                    || (location.accuracy as f32 / old_location.accuracy as f32) < 1.0
                    || (time_since_last_location > 15
                        && (location.accuracy as f32 / old_location.accuracy as f32) < 1.5)
                    || time_since_last_location > 30
                {
                    self.location_sending_player = Some(by_player);
                    self.player_location_counts
                        .insert(by_player, (total_count + 1, accepted_count + 1));
                    return Some(self.definitely_add_location(location, by_player));
                }
                None
            }
        }
    }

    fn definitely_add_location(
        &mut self,
        location: DetailedLocation,
        by_player: u64,
    ) -> DetailedLocation {
        self.current_location = Some(location.clone());
        self.location_sending_player = Some(by_player);
        match self.locations.last() {
            None => self.locations.push(location.clone().into()),
            Some(old_loc) => {
                let new_loc = MinimalLocation::from(location.clone());
                if geo::Geodesic.distance(old_loc.as_point(), new_loc.as_point()) > 20.0
                    && new_loc.timestamp - old_loc.timestamp > 10
                {
                    self.locations.push(new_loc);
                }
            }
        }
        location
    }

    /// Returns the team's current location as a geo `Point`.
    pub fn location_as_point(&self) -> Option<geo::Point<f64>> {
        self.current_location
            .clone()
            .map(|l| geo::Point::from((l.latitude as f64, l.longitude as f64)))
    }

    /// Returns the team's current location
    pub fn location(&self) -> Option<(f32, f32)> {
        self.current_location
            .clone()
            .map(|l| (l.latitude, l.longitude))
    }

    pub fn seen_challenges(&self) -> Vec<Challenge> {
        let mut ret = Vec::new();
        for p in &self.periods {
            match &p.context {
                PeriodContext::CompletedChallenge {
                    title,
                    description,
                    translated_titles,
                    translated_descriptions,
                    zone: _,
                    points,
                    id,
                    not_completed,
                } => {
                    ret.push(Challenge {
                        title: title.clone(),
                        description: description.clone(),
                        translated_titles: translated_titles.clone(),
                        translated_descriptions: translated_descriptions.clone(),
                        points: *points,
                        id: *id,
                    });
                    ret.append(&mut not_completed.clone());
                }
                PeriodContext::Caught {
                    catcher_team: _,
                    bounty: _,
                    not_completed,
                    catcher_period_id: _,
                } => {
                    ret.append(&mut not_completed.clone());
                }
                _ => (),
            }
        }
        ret
    }

    /// Resets the team and has it start out as a gatherer team
    ///
    /// # Errors
    ///
    /// The team's zone has to be the starting zone. If that can't be found, a `NotFound` error is
    /// returned.
    pub fn start_runner(&mut self, context: &SessionContext) -> Result<(), commands::Error> {
        self.reset(context)?;
        self.generate_challenges(context);
        Ok(())
    }

    /// Resets the team and has it start out as a hunter team
    ///
    /// # Errors
    ///
    /// The team's zone has to be the starting zone. If that can't be found, a `NotFound` error is
    /// returned.
    pub fn start_catcher(&mut self, context: &SessionContext) -> Result<(), commands::Error> {
        self.reset(context)?;
        self.role = TeamRole::Catcher;
        self.points = context.config.bounty_start_points;
        Ok(())
    }

    /// Removes the team's grace period end timer and returns a cancel request if it exists
    ///
    /// This method is currently used in the team's reset method as well as in the game stop method.
    /// That's why it's not just inlined below.
    pub fn cancel_timer(&mut self) -> Option<RuntimeRequest> {
        if self.grace_period_end.is_some() {
            let request = self
                .grace_period_end
                .clone()
                .expect("this shouldn't go wrong, checked for this just a few lines above >:(")
                .cancel_request();
            self.grace_period_end = None;
            Some(request)
        } else {
            None
        }
    }

    /// Resets the team's points, bounty and other in game attributes.
    ///
    /// # Errors
    ///
    /// The team's zone has to be the starting zone. If that can't be found, a `NotFound` error is
    /// returned.
    pub fn reset(
        &mut self,
        context: &SessionContext,
    ) -> Result<Option<RuntimeRequest>, commands::Error> {
        self.challenges = Vec::new();
        self.periods = Vec::new();
        self.locations = Vec::new();
        self.role = TeamRole::Runner;
        self.points = 0;
        self.bounty = 0;
        self.current_sector_id = None;
        self.player_location_counts = HashMap::new();
        self.current_location = None;
        self.location_sending_player = None;
        self.current_zone_id = context
            .engine_context
            .zone_db
            .find(|z| z.zone == context.config.start_zone)
            .ok_or(Error::NotFound("config start zone".into()))?
            .id;
        Ok(self.cancel_timer())
    }

    /// Generates new challenges for the team
    pub fn generate_challenges(&mut self, context: &SessionContext) {
        // Challenge selection is the perhaps most complicated part of the game, so I think it
        // warrants some good commenting. The process for challenge generation differs mainly based
        // on the generation period. There are (currently) 5 of them. In this function, the current
        // period is obtained in the form of an enum from a top level function and a match
        // expression is used to perform different actions depending on the period. Note that the
        // challenge generation process is completely different from period to period, so the match
        // expression actually makes up almost the entire function body.

        type Filter = Rc<dyn Fn(&DBEntry<'_, ChallengeEntry>) -> bool>;
        type GenInfo = (Vec<Filter>, GC);

        /// Generation Context
        ///
        /// is used locally to conveniently represent some info about how the challenge should be
        /// generated.
        struct GC {
            pub context: &'static str,
            pub zone_zoneables: bool,
            pub allowed_zones: Option<Vec<u64>>,
        }

        impl GC {
            pub fn new(context: &'static str) -> Self {
                GC {
                    context,
                    zone_zoneables: true,
                    allowed_zones: None,
                }
            }

            pub fn allow_zones(mut self, allowed_zones: Vec<u64>) -> Self {
                self.allowed_zones = Some(allowed_zones);
                self
            }

            pub fn dont_zone(mut self) -> Self {
                self.zone_zoneables = false;
                self
            }
        }

        let zone_entries = context.engine_context.zone_db;
        let config = &context.config;
        let raw_challenges = context.engine_context.challenge_db.get_all();
        let team_zone = match zone_entries.get(self.current_zone_id) {
            Ok(zone) => Some(zone),
            Err(err) => {
                error!(
                    "Engine: team {} is in a zone that is not in db, \
                        proceeding with fewer filters and no distance: {}",
                    self.name, err
                );
                None
            }
        };
        let points_to_top = context
            .top_team_points
            .map(|p| p.saturating_sub(self.points));

        let challenge_sets = config.challenge_sets.clone();
        let challenge_set_filter: Filter = Rc::new(move |c| -> bool {
            challenge_sets.iter().any(|s| c.contents.sets.contains(s))
        });

        let approved_status_filter: Filter = Rc::new(|c| -> bool {
            matches!(
                c.contents.status,
                ChallengeStatus::Approved | ChallengeStatus::Refactor
            )
        });

        let periods = self.periods.clone();

        let not_completed_filter: Filter = Rc::new(move |c| -> bool {
            periods
                .iter()
                .filter_map(|p| match &p.context {
                    PeriodContext::CompletedChallenge {
                        title: _,
                        description: _,
                        translated_titles: _,
                        translated_descriptions: _,
                        zone: _,
                        points: _,
                        not_completed: _,
                        id,
                    } => Some(id),
                    _ => None,
                })
                .all(|i| *i != c.id)
        });

        let mut seen_ids: Vec<u64> = self.seen_challenges().iter().map(|c| c.id).collect();
        seen_ids.sort();
        seen_ids.dedup();
        let not_seen_filter: Filter =
            Rc::new(move |c| -> bool { seen_ids.binary_search(&c.id).is_err() });

        let specific_filter: Filter = Rc::new(|c| -> bool {
            matches!(
                c.contents.kind,
                ChallengeType::Kaff | ChallengeType::Ortsspezifisch | ChallengeType::Zoneable
            )
        });

        let unspecific_filter: Filter = Rc::new(|c| -> bool {
            matches!(
                c.contents.kind,
                ChallengeType::Zoneable | ChallengeType::Unspezifisch
            )
        });

        let zkaff_filter: Filter =
            Rc::new(|c| -> bool { matches!(c.contents.kind, ChallengeType::ZKaff) });

        let perim_max_kaff = config.perim_max_kaff;
        let max_kaff_filter: Filter = Rc::new(move |c| -> bool {
            c.contents.kaffskala.is_none()
                || matches!(
                c.contents.kaffskala,
                Some(x) if x as u64 <= perim_max_kaff)
        });

        let regio_filter: Filter =
            Rc::new(|c| -> bool { matches!(c.contents.kind, ChallengeType::Regionsspezifisch) });

        let team_zone_2 = team_zone.as_ref().map(|c| c.clone_contents());
        let dist_range = config.normal_period_far_distance_range.clone();
        let far_filter: Filter = Rc::new(move |c| -> bool {
            if let Some(zone) = &team_zone_2 {
                dist_range.contains(&c.contents.distance(&zone.as_borrowed()))
            } else {
                true
            }
        });

        let team_zone_2 = team_zone.as_ref().map(|c| c.clone_contents());
        let dist_range = config.normal_period_near_distance_range.clone();
        let near_filter: Filter = Rc::new(move |c| -> bool {
            match &team_zone_2 {
                Some(zone) => dist_range.contains(&c.contents.distance(&zone.as_borrowed())),
                None => true,
            }
        });

        let sector_entries = context.engine_context.sector_db;
        let team_sector = self
            .current_sector_id
            .and_then(|id| match sector_entries.get(id) {
                Ok(sector) => Some(sector),
                Err(err) => {
                    error!(
                        "Engine: team {} is in a sector that is not in db, \
                        continuing with assumption that team has no sector: {}",
                        self.name, err
                    );
                    None
                }
            });

        // If the sector is None or Zone is not 110, we use Zone adjacency (i.e. the "sectors" field from zones sheet)
        // If it is Some, we use Sector adjacency (i.e. the "neighbors" field from sectors sheet)
        // both of these are Strings of capital letters representing sectors (e.g. "XOD")

        let centre_zone = match zone_entries.find(|z| z.zone == config.centre_zone) {
            Some(centre_zone) => centre_zone,
            None => {
                error!(
                    "Engine: EXTREMELY BAD ERROR: \
                    couldn't find centre zone during challenge selection, \
                    giving up"
                );
                return;
            }
        };

        let adjacent_sectors: Vec<u64> = if let Some(team_zone) = &team_zone {
            let current_zone = team_zone.contents.zone;
            if current_zone == 110 {
                if let Some(sector) = &team_sector {
                    sector.contents.neighbours.clone()
                } else {
                    team_zone.contents.sectors.clone()
                }
            } else {
                team_zone.contents.sectors.clone()
            }
        } else {
            centre_zone.contents.sectors.clone()
        };

        let sector_filter: Filter = Rc::new(move |c| -> bool {
            c.contents
                .sector
                .iter()
                .any(|sector| adjacent_sectors.contains(sector))
        });

        let select_challenge =
            |filters: Vec<Filter>, already_in_filter: Filter, gc: GC| -> Option<InOpenChallenge> {
                let combined_filter: Filter = Rc::new(move |c| filters.iter().all(|f| f(c)));
                let filter_list_list: Vec<Vec<Filter>> = vec![
                    vec![
                        already_in_filter.clone(),
                        approved_status_filter.clone(),
                        challenge_set_filter.clone(),
                        not_completed_filter.clone(),
                        not_seen_filter.clone(),
                        combined_filter.clone(),
                    ],
                    vec![
                        already_in_filter.clone(),
                        approved_status_filter.clone(),
                        challenge_set_filter.clone(),
                        not_completed_filter.clone(),
                        combined_filter.clone(),
                    ],
                    vec![
                        approved_status_filter.clone(),
                        combined_filter.clone(),
                        already_in_filter.clone(),
                    ],
                    vec![approved_status_filter.clone()],
                    vec![Rc::new(|_| true)],
                ];
                filter_list_list.into_iter().enumerate().fold(
                    None,
                    |prev: Option<InOpenChallenge>, (index, filter_list)| match prev {
                        Some(c) => Some(c),
                        None => {
                            if index >= 1 {
                                warn!(
                                    "Engine: Failed to select {} \
                                        challenge for team {}, \
                                        trying with filter list {} instead",
                                    gc.context, self.name, index
                                )
                            }
                            raw_challenges
                                .iter()
                                .filter(|&c: &_| filter_list.iter().all(|f| f(c)))
                                .collect::<Vec<_>>()
                                .choose(&mut rng())
                                .map(|c| {
                                    c.contents.challenge(
                                        gc.zone_zoneables,
                                        centre_zone.clone(),
                                        team_zone.clone().unwrap_or(centre_zone.clone()),
                                        gc.allowed_zones.clone(),
                                        c.id,
                                        points_to_top,
                                        context,
                                    )
                                })
                        }
                    },
                )
            };

        let gen_infos: Vec<GenInfo> = match get_period(config) {
            GenerationPeriod::Specific => {
                // The specific period challenge generation is used at the very start of the game
                // and it is the most simple. Three challenges are generated and they must all be
                // specific.
                (0..config.num_challenges)
                    .map(|_| (vec![specific_filter.clone()], GC::new("specific")))
                    .collect()
            }
            GenerationPeriod::Normal => {
                // Normal period challenge generation generates three different kinds of
                // challenges.
                // 1. A specific challenge that is close by
                // 2. either a specific challenge that is far away or a region-specific challenge
                // 3. an unspecific challenge.
                //
                // This system is designed for exactly 3 challenges, but for completeness, there
                // should be a fallback for different challenge amounts. If more or fewer than 3
                // challenges are requested, all challenges will be generated the same way as
                // during the specific period save one which will be unspecific.

                if config.num_challenges == 3 {
                    let is_regio = rng().random_bool(match config.regio_ratio {
                        ..=0.0 => 0.0,
                        1.0.. => 1.0,
                        other => other,
                    });
                    trace!("chose whether close challenge is regio: is_regio = {is_regio}");
                    vec![
                        if is_regio {
                            (vec![regio_filter], GC::new("regionspecific").dont_zone())
                        } else {
                            (
                                vec![specific_filter.clone(), near_filter],
                                GC::new("normal near").allow_zones(
                                    team_zone
                                        .clone()
                                        .unwrap_or(centre_zone.clone()) // failsafe for critical error
                                        .contents
                                        .zones_with_distance(
                                            config.normal_period_near_distance_range.clone(),
                                        ),
                                ),
                            )
                        },
                        (
                            vec![specific_filter.clone(), far_filter],
                            GC::new("normal far").allow_zones(
                                team_zone
                                    .clone()
                                    .unwrap_or(centre_zone.clone()) // failsafe for critial error
                                    .contents
                                    .zones_with_distance(
                                        config.normal_period_far_distance_range.clone(),
                                    ),
                            ),
                        ),
                        (vec![unspecific_filter], GC::new("unspecific").dont_zone()),
                    ]
                } else {
                    (1..config.num_challenges)
                        .map(|_| (vec![specific_filter.clone()], GC::new("specific")))
                        .chain(vec![(
                            vec![unspecific_filter],
                            GC::new("unspecific").dont_zone(),
                        )])
                        .collect()
                }
            }
            GenerationPeriod::Perimeter(ratio) => {
                // Perimeter period challenge generation generates three different kinds of challenges
                // based on perim distance. The current perim distance changes fluidly with time passing.
                // It lerps from the maximum distance to the minimum distance as defined by the config
                // using the ratio. The perim distance describes the distance from zone 110 in minutes.
                // 1. A far challenge, i.e. a challenge with perim distance in the upper half of the
                //    current perim distance. It is specific and may not be zoneable, but it may be region-specific.
                // 2. A near challenge, i.e. a challenge with perim distance in the lower half of the
                //    current perim distance. It is specific, may be zoneable, but not region-specific.
                // 3. An unspecific challenge, i.e... Well it's just an unspecific challenge.
                //
                // Also, all of these challenges have a maximum kaffness value which is constant because I
                // can't be bothered.
                //
                // This system is designed for exactly 3 challenges, but for completeness, there
                // should be a fallback for different challenge amounts. If more or fewer than 3
                // challenges are requested, all challenges will be generated the same way as
                // during the specific period save one which will be unspecific.

                if config.num_challenges == 3 {
                    let max_perim = lerp(
                        config.perim_distance_range.end,
                        config.perim_distance_range.start,
                        ratio,
                    );
                    trace!("calculated perimeter: {max_perim} min");
                    let perim_near_zones =
                        centre_zone.contents.zones_with_distance(0..(max_perim / 2));
                    trace!("calculated perim near zones: {:?}", perim_near_zones);
                    let perim_near_zones_2 = perim_near_zones.clone();
                    let perim_near_filter: Filter = Rc::new(move |c| -> bool {
                        c.contents
                            .zone
                            .iter()
                            .any(|z| perim_near_zones_2.contains(z))
                    });
                    let perim_far_zones = centre_zone
                        .contents
                        .zones_with_distance((max_perim / 2)..max_perim);
                    trace!("calculated perim far zones: {:?}", perim_far_zones);
                    let perim_far_zones_2 = perim_far_zones.clone();
                    let perim_far_filter: Filter = Rc::new(move |c| -> bool {
                        c.contents
                            .zone
                            .iter()
                            .any(|z| perim_far_zones_2.contains(z))
                    });
                    vec![
                        (
                            vec![
                                specific_filter.clone(),
                                perim_far_filter,
                                max_kaff_filter.clone(),
                            ],
                            GC::new("perim far").allow_zones(perim_far_zones),
                        ),
                        (
                            vec![perim_near_filter, specific_filter, max_kaff_filter],
                            GC::new("perim near").allow_zones(perim_near_zones),
                        ),
                        (vec![unspecific_filter], GC::new("unspecific").dont_zone()),
                    ]
                } else {
                    (1..config.num_challenges)
                        .map(|_| (vec![specific_filter.clone()], GC::new("specific")))
                        .chain(vec![(
                            vec![unspecific_filter],
                            GC::new("unspecific").dont_zone(),
                        )])
                        .collect()
                }
            }
            GenerationPeriod::ZKaff(ratio) => {
                // ZKaff challenge generation works the same as perimeter generation, except that ratio of
                // the generated specific challenges will be ZKaff challenges. For increased consistency,
                // the probability is applied sequentially, first to the far challenge, then to the near
                // one. So if ratio = 0.5, the far challenge will always be a ZKaff challenge and the near
                // one never. If ratio = 0.75, the far challenge will always ZKaff and the near one has a
                // 50/50 chance.
                // Also, if there are not 3 challenges, we just generate all ZKaff save one unspecific.
                // The ZKaff challenges are to be generated in adjacent sectors to the team (not including the current sector)
                // If a team is not in zone 110, the closest/easiest-to-reach sectors will be taken instead
                // This is implemented in sector_filter

                if config.num_challenges == 3 {
                    // generating perim challenges with max max_perim
                    let max_perim = config.perim_distance_range.start;
                    trace!("calculating perim zones with perim {max_perim} min");
                    let perim_near_zones =
                        centre_zone.contents.zones_with_distance(0..max_perim / 2);
                    trace!("perim near zones calculated: {:?}", perim_near_zones);
                    let perim_near_zones_2 = perim_near_zones.clone();
                    let perim_near_filter: Filter = Rc::new(move |c| -> bool {
                        c.contents
                            .zone
                            .iter()
                            .any(|z| perim_near_zones_2.contains(z))
                    });
                    let perim_far_zones = centre_zone
                        .contents
                        .zones_with_distance(max_perim / 2..max_perim);
                    trace!("perim far zones calculated: {:?}", perim_far_zones);
                    let perim_far_zones_2 = perim_far_zones.clone();
                    let perim_far_filter: Filter = Rc::new(move |c| -> bool {
                        c.contents
                            .zone
                            .iter()
                            .any(|z| perim_far_zones_2.contains(z))
                    });
                    let (first, second) = if ratio < 0.0 {
                        (false, false)
                    } else if ratio < 0.5 {
                        (rng().random_bool(ratio * 2.0), false)
                    } else if ratio < 1.0 {
                        (true, rng().random_bool((ratio - 0.5) * 2.0))
                    } else {
                        (true, true)
                    };
                    trace!(
                        "rolled for whether the challenges will be zkaff \
                        with ratio {ratio}: {first}, {second}"
                    );
                    vec![
                        if first {
                            (
                                vec![zkaff_filter.clone(), sector_filter.clone()],
                                GC::new("zkaff"),
                            )
                        } else {
                            (
                                vec![
                                    specific_filter.clone(),
                                    perim_far_filter,
                                    max_kaff_filter.clone(),
                                ],
                                GC::new("perim far").allow_zones(perim_far_zones),
                            )
                        },
                        if second {
                            (vec![zkaff_filter, sector_filter], GC::new("zkaff"))
                        } else {
                            (
                                vec![specific_filter, perim_near_filter, max_kaff_filter],
                                GC::new("perim near").allow_zones(perim_near_zones),
                            )
                        },
                        (vec![unspecific_filter], GC::new("unspecific").dont_zone()),
                    ]
                } else {
                    (1..config.num_challenges)
                        .map(|_| {
                            (
                                vec![zkaff_filter.clone(), sector_filter.clone()],
                                GC::new("zkaff"),
                            )
                        })
                        .chain(vec![(
                            vec![unspecific_filter],
                            GC::new("unspecific").dont_zone(),
                        )])
                        .collect()
                }
            }
            GenerationPeriod::EndGame => {
                // End game challenge generation is relatively simple. 1 Challenge is ZKaff, the others are
                // unspecific. The restrictions on the one Zkaff challenge stay the same. No further restrictions apply.

                (1..config.num_challenges)
                    .map(|_| {
                        (
                            vec![unspecific_filter.clone()],
                            GC::new("unspecific").dont_zone(),
                        )
                    })
                    .chain(vec![(vec![zkaff_filter], GC::new("zkaff"))])
                    .collect()
            }
        };

        let mut challenges = Vec::new();
        for (filters, gc) in gen_infos {
            let already_ids: Vec<u64> = challenges.iter().map(|c: &InOpenChallenge| c.id).collect();
            let not_generated_filter: Filter = Rc::new(move |c| !already_ids.contains(&c.id));
            challenges.push(match select_challenge(filters, not_generated_filter, gc) {
                Some(c) => c,
                None => {
                    error!(
                        "Engine: EXTREMELY BAD ERROR: couldn't generate any challenges for team {}, giving up.",
                        self.name
                    );
                    return;
                }
            });
        }
        challenges.shuffle(&mut rng());
        self.challenges = challenges;
    }

    /// Adds a new period with the provided context and pictures to the team with the end time
    /// being now.
    fn new_period(&mut self, context: PeriodContext) {
        if let Some(current_location) = &self.current_location {
            self.locations.push(current_location.clone().into());
        }
        if self.locations.is_empty() {
            self.locations.push(MinimalLocation {
                latitude: 0.0,
                longitude: 0.0,
                timestamp: 0,
            });
        }
        self.periods.push(Period {
            context,
            pictures: Vec::new(),
            location_start_index: self
                .periods
                .last()
                .map(|p| p.location_end_index + 1)
                .unwrap_or(0),
            location_end_index: self.locations.len() - 1,
            end_time: chrono::Local::now().time(),
        });
    }

    /// Sets all the values inside that team that need to be set when it gets caught
    pub fn be_caught(&mut self, catcher_id: usize, catcher_period_id: usize) {
        self.new_period(PeriodContext::Caught {
            catcher_team: catcher_id,
            bounty: self.bounty,
            not_completed: self.challenges.iter().map(|c| c.to_sendable()).collect(),
            catcher_period_id,
        });
        self.grace_period_end = None;
        self.challenges.clear();
        self.role = TeamRole::Catcher;
        self.bounty = 0;
    }

    /// Sets all the values inside that team that need to be set when it has caught another team.
    /// Returns a `RuntimeRequest` that starts the grace period timer.
    pub fn have_caught(
        &mut self,
        caught_id: usize,
        catcher_id: usize,
        context: &mut SessionContext,
        caught_info: TeamEntry,
    ) -> RuntimeRequest {
        self.points += caught_info.bounty;
        self.current_zone_id = caught_info.current_zone_id;
        self.current_sector_id = caught_info.current_sector_id;
        self.bounty = 0;
        self.generate_challenges(context);
        self.role = TeamRole::Runner;
        let (request, timer) = context.engine_context.timer_tracker.timer(
            context.config.grace_period_duration,
            InternEngineCommand::TeamLeftGracePeriod {
                session_id: context.session_id,
                team_id: catcher_id,
            },
        );
        self.grace_period_end = Some(timer);
        self.new_period(PeriodContext::Catcher {
            caught_team: caught_id,
            bounty: caught_info.bounty,
            caught_period_id: caught_info.period_id(),
        });
        request
    }

    /// Sets all the values inside the team that need to be set if it just completed a challenge.
    /// Returns the completed challenge and, optionally, a `RuntimeRequest` that cencels the grace
    /// period end timer.
    pub fn complete_challenge(
        &mut self,
        id: usize,
        context: &SessionContext,
    ) -> Result<(InOpenChallenge, Option<RuntimeRequest>), commands::Error> {
        match self.challenges.get(id).cloned() {
            None => Err(commands::Error::NotFound(format!(
                "challenge with id/index {}",
                id
            ))),
            Some(completed) => {
                let request = self
                    .grace_period_end
                    .take()
                    .map(|hook| hook.cancel_request());
                self.points += completed.points;
                self.bounty += (completed.points as f64 * context.config.bounty_percentage) as u64;
                self.new_period(PeriodContext::CompletedChallenge {
                    title: completed.title.clone(),
                    description: completed.description.clone(),
                    translated_titles: completed.translated_titles.clone(),
                    translated_descriptions: completed.translated_descriptions.clone(),
                    zone: completed.zone,
                    points: completed.points,
                    id: completed.id,
                    not_completed: self
                        .challenges
                        .iter()
                        .filter(|c| c.id != completed.id)
                        .map(|c| c.to_sendable())
                        .collect(),
                });
                if let Some(zone) = completed.zone {
                    self.current_zone_id = zone;
                }
                self.current_sector_id = completed.sector;
                self.generate_challenges(context);
                Ok((completed, request))
            }
        }
    }
}

/// Challenge generation period
enum GenerationPeriod {
    Specific,
    Normal,
    Perimeter(f64),
    ZKaff(f64),
    EndGame,
}

/// Gets the currently applicable `GenerationPeriod` from the current time and a config.
fn get_period(config: &Config) -> GenerationPeriod {
    let mut now = chrono::Local::now().time();
    trace!("Calculating period at {now}");
    if now <= config.start_time + chrono::Duration::minutes(config.specific_minutes as i64) {
        trace!(
            "before start ({}) or in specific period ({} min): Specific",
            config.start_time, config.specific_minutes
        );
        GenerationPeriod::Specific
    } else if now >= config.end_time {
        trace!("after end ({}): EndGame", config.end_time);
        GenerationPeriod::EndGame
    } else {
        let wiggle = chrono::Duration::seconds(rng().random_range(
            -60 * config.time_wiggle_minutes as i64..=60 * config.time_wiggle_minutes as i64,
        ));
        now += wiggle;
        trace!("wiggled to {now}");
        let end_game_time = config.end_time - Dur::minutes(config.end_game_minutes as i64);
        let zürich_time = end_game_time - Dur::minutes(config.zkaff_minutes as i64);
        let perimeter_time = zürich_time - Dur::minutes(config.perimeter_minutes as i64);
        if now >= end_game_time {
            trace!("after end game time ({end_game_time}): EndGame");
            GenerationPeriod::EndGame
        } else if now >= zürich_time {
            let ratio = flerp(
                config.zkaff_ratio_range.start,
                config.zkaff_ratio_range.end,
                (now - zürich_time).num_minutes() as f64 / config.zkaff_minutes as f64,
            );
            trace!("after zürich time ({zürich_time}): ZKaff({ratio})");
            GenerationPeriod::ZKaff(ratio)
        } else if now >= perimeter_time {
            let ratio =
                (now - perimeter_time).num_minutes() as f64 / config.perimeter_minutes as f64;
            trace!("after perimeter time ({perimeter_time}): Perimeter({ratio})");
            GenerationPeriod::Perimeter(ratio)
        } else {
            trace!("none of the others apply: Normal");
            GenerationPeriod::Normal
        }
    }
}

/// It lerps
fn lerp(start: u64, end: u64, t: f64) -> u64 {
    (start as f64 + (end as f64 - start as f64) * t) as u64
}

/// It lerps
fn flerp(start: f64, end: f64, t: f64) -> f64 {
    start + (end - start) * t
}

fn filter_choose<T, P>(items: &mut [T], predicate: P) -> Option<&T>
where
    P: Fn(&T) -> bool,
{
    let len = items.len();
    for i in 0..len {
        let target = random_range(i..len);
        if predicate(&items[target]) {
            return Some(&items[target]);
        }
        items.swap(i, target);
    }
    None
}
