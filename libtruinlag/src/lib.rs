use enum_companion::EnumCompanion;
use image::{DynamicImage, ImageFormat};
use partially::Partial;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, str::FromStr};

#[cfg(feature = "api")]
pub mod api;

pub mod commands;

type Timestamp = i64; // seconds since epoch
type DayTimestamp = u32; // seconds since midnight

/// Contains config values for the game.
///
/// A `Config` is always a complete set of configuration values that can be used to run the game.
/// Since many of the values are very specific, obscure and unlikely to need change, a
/// `PartialConfig` can store overrides for only some of the values. A `PartialConfig` is saved
/// per session and can be made into a full config using `Config`'s implementation of `Default`.
#[derive(Debug, Clone, Serialize, Deserialize, EnumCompanion, Partial)]
#[partially(derive(Debug, Clone, Serialize, Deserialize, Default), skip_attributes)]
#[companion(
    derive_field(Debug, Serialize, Deserialize),
    derive_value(Debug, Serialize, Deserialize)
)]
pub struct Config {
    // Pointcalc
    /// At the very end of the point calculation process, the amount of points calculated is
    /// randomised a bit, so that the points don't look to sterile. This is done with a normal
    /// distribution where the standard deviation is a fraction of the points calculated. This
    /// value corresponds to that fraction.
    /// *Recommended Value:* **0.05**
    pub relative_standard_deviation: f64,
    /// The Kaffskala is system to measure how out-of-the-way and hard to reach a place is. The
    /// more kaffig a place is, the more points it should give. Kaffness ranges from 1 to 6.
    /// *Recommended Value:* **90**
    pub points_per_kaffness: u64,
    /// The transit grade is a system to measure how well-accessible a place is by transit. It is
    /// [provided by the canton of Zürich](https://geo.zh.ch). Less accessible places should give
    /// more points. Transit grade ranges from 1 to 6.
    /// *Recommended Value:* **20**
    pub points_per_grade: u64,
    /// For certain challenges, teams need to walk. Such challenges should give more points,
    /// depending on how long the team has to walk to solve it.
    /// *Recommended Value:* **10**
    pub points_per_walking_minute: u64,
    /// For certain challenges, teams have to wait around. Such challenges should give more points,
    /// depending on the how long the team has to wait.
    /// *Recommended Value:* **10**
    pub points_per_stationary_minute: u64,
    /// Since challenges are selected randomly, some challenges may be further from the team than
    /// others. The longer the team has to travel, the more points the challenge should give.
    /// The points p for minutes travelled t are calculated based on the exponent e and the
    /// multiplier m using the formula $p = m * (t^e)$.
    /// *Recommended Value:* **1.4**
    pub travel_minutes_exponent: f32,
    /// Since challenges are selected randomly, some challenges may be further from the team than
    /// others. The longer the team has to travel, the more points the challenge should give.
    /// The points p for minutes travelled t are calculated based on the exponent e and the
    /// multiplier m using the formula $p = m * (t^e)$.
    /// *Recommended Value:* **3.0**
    pub travel_minutes_multiplier: f32,
    /// Zoneables get points like unspecific challenges. If they are made to be specific, they
    /// should receive a boost in points.
    /// *Recommended Value:* **100**
    pub points_for_zoneable: u64,
    /// Stations that, once reached, have only one way back, should get a boost in points.
    /// *Recommended Value:* **50**
    pub zkaff_points_for_dead_end: u64,
    /// Stations in Zürich should get more points depending on how far from the closest train
    /// station they are.
    /// Points p for station distance s (in metres) are calculated based on the divisor d using the
    /// formula $p = \frac{s}{d}$.
    /// *Recommended Value:* **20**
    pub zkaff_station_distance_divisor: u64,
    /// Stations in Zürich should get more points depending on how long it takes to get to HB.
    /// *Recommended Value:* **5**
    pub zkaff_points_per_minute_to_hb: u64,
    /// Stations in Zürich should get more points depending on how few departures they have.
    /// Points p for departures d (per hour) are calculated based on the exponent e, the base b and
    /// the multiplier m using the formula $p = m(b-d^e)$.
    /// *Recommended Value:* **1/3**
    pub zkaff_departures_exponent: f32,
    /// Stations in Zürich should get more points depending on how few departures they have.
    /// Points p for departures d (per hour) are calculated based on the exponent e, the base b and
    /// the multiplier m using the formula $p = m(b-d^e)$.
    /// *Recommended Value:* **7.0**
    pub zkaff_departures_base: f32,
    /// Stations in Zürich should get more points depending on how few departures they have.
    /// Points p for departures d (per hour) are calculated based on the exponent e, the base b and
    /// the multiplier m using the formula $p = m(b-d^e)$.
    /// *Recommended Value:* **32.0**
    pub zkaff_departures_multiplier: f32,
    /// If a challenge has fixed points, it does not follow normal point calculation. In order to
    /// avoid imbalance, if the regularly calcuted points minus the fixed points are more than
    /// fixed_cutoff_mult times as large than the fixed points, the regular points minus the fixed
    /// points are used.
    pub fixed_cutoff_mult: f32,

    // underdog system
    /// Teams that are far behind first place should get a subtle boost in points. The starting
    /// difference determines how far behind a team must be for the boost to start to kick in.
    /// *Recommended Value:* **1000**
    pub underdog_starting_difference: u64,
    /// Teams that are far behind first place should get a subtle boost in points. For each 1000
    /// points they are behind, their challenges should give a fraction of their initial point
    /// count more points.
    /// *Recommended Value:* **0.25**
    pub underdog_multiplyer_per_1000: f32,

    // perimeter system
    /// While the perimeter tries to limit the playing area, teams shouldn't get challenges that
    /// are too out-of-the-way anymore. During the perimeter period, the kaffness of challenges
    /// should be limited to a certain maximum (inclusive).
    /// *Recommended Value:* **4**
    pub perim_max_kaff: u64,
    /// The perimeter period tries to slowly limit the playing area. In the beginning, only
    /// challenges that are very far (in terms of travel time in minutes) from HB should be
    /// discarded and at the end, only relatively close challenges should remain.
    /// *Recommended Value:* **20..61**
    pub perim_distance_range: std::ops::Range<u64>,

    // distances
    /// During normal period, one challenge generated should be close by. This limits challenges to
    /// ones that are a certain number of minutes in terms of travel time away.
    /// *Recommended Value:* **0..26**
    pub normal_period_near_distance_range: std::ops::Range<u64>,
    /// During normal period, one challenge generated should be far away. This limits challenges to
    /// ones that are a certain number of minutes in terms of travel time away.
    /// *Recommended Value:* **40..71**
    pub normal_period_far_distance_range: std::ops::Range<u64>,

    // Zonenkaff
    /// Zones that are connected to fewer than 6 zones should give more points depending on how
    /// many fewer than 6 there are.
    /// *Recommended Value:* **15**
    pub points_per_connected_zone_less_than_6: u64,
    /// Zones should give more points depending on how badly they are connected. The bad
    /// connectivity index i is calculated with the number of connections the zone has c using the
    /// formula $i = 6 - sqrt{c}$.
    /// *Recommended Value:* **25**
    pub points_per_bad_connectivity_index: u64,
    /// Zones that have no train running through should give more points.
    /// *Recommended Value:* **30**
    pub points_for_no_train: u64,
    /// Zones that are very inaccessible for some miscellaneous reason should give more points.
    /// *Recommended Value:* **50**
    pub points_for_mongus: u64,

    // challenge generation
    /// The centre zone is the zone that the game converges to during its later hours. It should be
    /// the same as the one containing all the ZKaff challenges, so zone 110.
    /// *Recommended Value:* **110**
    pub centre_zone: u64,
    /// The ids of the challenge sets the game should be played with. Depends on the challenge sets
    /// present in the db, so check those before setting this value.
    /// *Recommended Value:* **¯\\\_\(ツ\)\_/¯**
    pub challenge_sets: Vec<u64>,
    /// How many challenges gatherers should be able to choose from. The game design, as well as
    /// the challenge selection algorithm are finely tuned for *3* challenges, but technically any
    /// value >= 2 should work.
    /// *Recommended Value:* **3**
    pub num_challenges: u64,
    /// Some normal period far challenges should be replaced with regionspecific ones at random.
    /// Determine the ratio/probability. The value should be between 0 and 1.
    /// *Recommended Value:* **0.4**
    pub regio_ratio: f64,
    /// During the ZKaff period, depending how deep into the zkaff period, a certain fraction of
    /// specific challenges generated should be ZKaff. At the beginning, only a small fraction and
    /// at the end a large fraction. A fraction above 1 means that 100% of challenges will be ZKaff
    /// before the end of the period already.
    /// *Recommended Value:* **0.2..1.2**
    pub zkaff_ratio_range: std::ops::Range<f64>,

    // miscellaneous game options
    /// How many players should be hunters. This depends on how many players participate. Around
    /// 40% is recommended and 35% if less experienced teams are present.
    /// *Recommended Value:* **~40% of the player count (rounded down)**
    pub num_catchers: u64,
    /// The ZVV zone in which the game starts (the zone, not its id).
    /// *Recommended Value:* **Zone in which the game starts (probably 110)**
    pub start_zone: u64,
    /// Whenever a team catches another, they should be invincible and invisible for some amount of
    /// time, so that they don't immediately get caught again and have time to regroup and move
    /// away.
    /// *Recommended Value:* **15 minutes**
    pub grace_period_duration: chrono::TimeDelta,

    // Bounty system
    /// When a team becomes gatherer, they should start off with a certain bounty. Or not, we have
    /// found that it makes more sense if they don't have any starting bounty.
    /// *Recommended Value:* **0**
    pub bounty_base_points: u64,
    /// When a team starts as hunter, they are immediately disadvantaged and should therefore
    /// receive some amount of points in compensation.
    /// *Recommended Value:* **500**
    pub bounty_start_points: u64,
    /// Whenever a team completes a challenge, their bounty should increase, so that they become a
    /// more attractive target. That amount should be some fraction of the points they earn from
    /// completing the challenge.
    /// *Recommended Value:* **0.3**
    pub bounty_percentage: f64,

    // Times
    /// The planned game start time. Probably in the morning, depends on the planning.
    /// *Recommended Value:* **Whenever you start the game, we often do 09:00**
    pub start_time: chrono::NaiveTime,
    /// The planned game end time. Probably in the evening, depends on the planning.
    /// *Recommended Value:* **Whenever you want to end the game, we often do 17:00**
    pub end_time: chrono::NaiveTime,
    /// Right at the start of the game, all challenges should be specific, so that the teams spread
    /// out. Thus, for a certain amount of minutes after the start of the game, the specific period
    /// takes place. It shouldn't be too short in case a team gets a challenge that is at the
    /// starting location.
    /// *Recommended Value:* **15**
    pub specific_minutes: u64,
    /// For a certain amount of minutes before the ZKaff period starts, the perimeter period should
    /// get teams out of the far flung corners of the map and towards the centre.
    /// *Recommended Value:* **90**
    pub perimeter_minutes: u64,
    /// For a certain amount of minutes before the end game period, the ZKaff period should slowly
    /// transition the specific challenges to ZKaff challenges.
    /// *Recommended Value:* **120**
    pub zkaff_minutes: u64,
    /// For a certain amount of minutes right before the end of the game, more challenges should be
    /// unspecific, so that most teams still have a challenge that is possible for them.
    /// *Recommended Value:* **45**
    pub end_game_minutes: u64,
    /// In order to prevent players (and especially organisers) from planning around the challenge
    /// generation periods, their borders should be reandomised by a certain amount of minutes.
    /// That means that any period may start that amount of minutes before or after the configured
    /// time. That does not affect the specific period.
    /// *Recommended Value:* **7**
    pub time_wiggle_minutes: u64,

    // Fallback Defaults
    /// If all else fails during challenge generation, there should be some sort of a fallback
    /// title for the challenge.
    /// *Recommended Value:* **[Kreative Titel]**
    pub default_challenge_title: String,
    /// If all else fails during challenge generation, there should be some sort of a fallback
    /// description for the challenge.
    /// *Recommended Value:* **Ihr händ Päch, die Challenge isch leider unlösbar. Ihr müend e
    /// anderi uswähle.**
    pub default_challenge_description: String,

    // additional options
    /// The teams should all have a unique colour. If no colour is specified for a team, they
    /// should have assigned a default colour to them.
    /// *Recommended Value:* **At least 8 different colours**
    pub team_colours: Vec<Colour>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            relative_standard_deviation: 0.05,
            points_per_kaffness: 90,
            points_per_grade: 20,
            points_per_walking_minute: 10,
            points_per_stationary_minute: 10,
            travel_minutes_exponent: 1.4,
            travel_minutes_multiplier: 3.0,
            points_for_zoneable: 100,
            zkaff_points_for_dead_end: 50,
            zkaff_station_distance_divisor: 20,
            zkaff_points_per_minute_to_hb: 5,
            zkaff_departures_exponent: 1.0 / 3.0,
            zkaff_departures_multiplier: 32.0,
            zkaff_departures_base: 7.0,
            fixed_cutoff_mult: 2.0,
            underdog_starting_difference: 1000,
            underdog_multiplyer_per_1000: 0.25,
            perim_max_kaff: 4,
            perim_distance_range: 24..61,
            normal_period_near_distance_range: 0..26,
            normal_period_far_distance_range: 40..71,
            points_per_bad_connectivity_index: 25,
            points_per_connected_zone_less_than_6: 15,
            points_for_no_train: 30,
            points_for_mongus: 50,
            centre_zone: 110,
            challenge_sets: Vec::new(),
            regio_ratio: 0.4,
            zkaff_ratio_range: 0.3333..1.3333,
            num_catchers: 3,
            num_challenges: 3,
            start_zone: 110,
            grace_period_duration: chrono::TimeDelta::minutes(15),
            bounty_base_points: 0,
            bounty_start_points: 500,
            bounty_percentage: 0.3,
            start_time: chrono::NaiveTime::from_hms_opt(9, 0, 0)
                .expect("This is hardcoded and should never fail"),
            end_time: chrono::NaiveTime::from_hms_opt(17, 0, 0)
                .expect("This is hardcoded and should never fail"),
            specific_minutes: 15,
            perimeter_minutes: 90,
            zkaff_minutes: 90,
            end_game_minutes: 30,
            time_wiggle_minutes: 7,
            default_challenge_title: "[Kreative Titel]".into(),
            default_challenge_description:
                "Ihr hend Päch, die Challenge isch unlösbar. Ihr müend e anderi uswähle.".into(),
            team_colours: vec![
                Colour {
                    r: 221,
                    g: 142,
                    b: 199,
                },
                Colour {
                    r: 88,
                    g: 186,
                    b: 134,
                },
                Colour {
                    r: 101,
                    g: 173,
                    b: 238,
                },
                Colour {
                    r: 220,
                    g: 155,
                    b: 79,
                },
                Colour {
                    r: 174,
                    g: 156,
                    b: 240,
                },
                Colour {
                    r: 13,
                    g: 185,
                    b: 196,
                },
                Colour {
                    r: 166,
                    g: 174,
                    b: 78,
                },
                Colour {
                    r: 239,
                    g: 140,
                    b: 136,
                },
                Colour {
                    r: 215,
                    g: 170,
                    b: 236,
                },
                Colour {
                    r: 161,
                    g: 184,
                    b: 253,
                },
                Colour {
                    r: 102,
                    g: 198,
                    b: 233,
                },
                Colour {
                    r: 97,
                    g: 203,
                    b: 184,
                },
                Colour {
                    r: 154,
                    g: 198,
                    b: 130,
                },
                Colour {
                    r: 212,
                    g: 183,
                    b: 105,
                },
                Colour {
                    r: 245,
                    g: 167,
                    b: 133,
                },
                Colour {
                    r: 245,
                    g: 162,
                    b: 187,
                },
            ],
        }
    }
}

#[derive(Partial, Debug, Clone, Serialize, Deserialize)]
#[partially(derive(Debug, Clone, Serialize, Deserialize, Default))]
pub struct GameConfig {
    pub num_catchers: u64,
    pub start_zone: u64,
    pub start_time: chrono::NaiveTime,
    pub end_time: chrono::NaiveTime,
    pub challenge_sets: Vec<u64>,
}

impl From<Config> for GameConfig {
    fn from(value: Config) -> Self {
        Self {
            num_catchers: value.num_catchers,
            start_zone: value.start_zone,
            start_time: value.start_time,
            end_time: value.end_time,
            challenge_sets: value.challenge_sets,
        }
    }
}

impl From<PartialGameConfig> for PartialConfig {
    fn from(value: PartialGameConfig) -> Self {
        Self {
            num_catchers: value.num_catchers,
            start_zone: value.start_zone,
            start_time: value.start_time,
            end_time: value.end_time,
            challenge_sets: value.challenge_sets,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetailedLocation {
    pub latitude: f32,
    pub longitude: f32,
    /// accuracy in metres
    pub accuracy: u16,
    /// heading in degrees. 0º is north (hopefully)
    pub heading: f32,
    /// speed in m/s
    pub speed: f32,
    pub timestamp: Timestamp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinimalLocation {
    pub latitude: f32,
    pub longitude: f32,
    pub timestamp: Timestamp,
}

#[cfg(feature = "with_geo")]
impl MinimalLocation {
    pub fn as_point(&self) -> geo::Point<f64> {
        geo::Point::from((self.latitude as f64, self.longitude as f64))
    }
}

impl From<DetailedLocation> for MinimalLocation {
    fn from(value: DetailedLocation) -> Self {
        MinimalLocation {
            latitude: value.latitude,
            longitude: value.longitude,
            timestamp: value.timestamp,
        }
    }
}

impl PartialEq for MinimalLocation {
    fn eq(&self, other: &Self) -> bool {
        self.latitude == other.latitude && self.longitude == other.longitude
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A binary JPEG-encoded picture. It *should* always be a valid JPEG.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RawPicture {
    data: Vec<u8>,
}

/// A binary JPEG-encoded picture with some metadata. It *should*
/// always be a valid JPEG.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Picture {
    pub data: RawPicture,
    pub is_thumbnail: bool,
    pub id: u64,
}

impl TryFrom<DynamicImage> for RawPicture {
    type Error = image::ImageError;
    fn try_from(img: DynamicImage) -> Result<Self, image::ImageError> {
        Self::from_img(img)
    }
}

impl From<RawPicture> for DynamicImage {
    fn from(jpeg: RawPicture) -> Self {
        jpeg.try_into_img().unwrap()
    }
}

impl From<RawPicture> for Vec<u8> {
    fn from(value: RawPicture) -> Self {
        value.data
    }
}

impl RawPicture {
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, image::ImageError> {
        Self::from_img(image::load_from_memory_with_format(
            &bytes,
            ImageFormat::Jpeg,
        )?)
    }

    pub fn from_img(img: DynamicImage) -> Result<Self, image::ImageError> {
        let mut buff = std::io::Cursor::new(Vec::new());
        img.write_to(&mut buff, ImageFormat::Jpeg)?;
        Ok(Self {
            data: buff.into_inner(),
        })
    }

    pub fn try_into_img(self) -> Result<DynamicImage, image::ImageError> {
        image::load_from_memory_with_format(&self.data, ImageFormat::Jpeg)
    }

    pub fn get_bytes(&self) -> Vec<u8> {
        self.data.clone()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct GameSession {
    pub name: String,
    pub mode: Mode,
    pub id: u64,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
pub enum ChallengeType {
    Kaff,
    Ortsspezifisch,
    Regionsspezifisch,
    Unspezifisch,
    Zoneable,
    ZKaff,
}

impl FromStr for ChallengeType {
    type Err = TextError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().replace("_", "").as_str() {
            "kaff" => Ok(Self::Kaff),
            "ortsspezifisch" => Ok(Self::Ortsspezifisch),
            "regionsspezifisch" => Ok(Self::Regionsspezifisch),
            "unspezifisch" => Ok(Self::Unspezifisch),
            "zoneable" => Ok(Self::Zoneable),
            "zkaff" => Ok(Self::ZKaff),
            _ => Err(TextError(format!(
                "failed parsing \"{}\" as ChallengeType",
                s
            ))),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub enum TeamRole {
    Runner,
    Catcher,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub enum RandomPlaceType {
    Zone,
    SBahnZone,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum ChallengeStatus {
    Approved,
    Edited,
    Rejected,
    Glorious,
    ToSort,
    Refactor,
}

#[derive(Debug)]
pub struct TextError(pub String);

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for TextError {}

impl From<&str> for TextError {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl FromStr for ChallengeStatus {
    type Err = TextError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().replace("_", "").as_str() {
            "approved" => Ok(Self::Approved),
            "edited" => Ok(Self::Edited),
            "rejected" => Ok(Self::Rejected),
            "glorious" => Ok(Self::Glorious),
            "tosort" => Ok(Self::ToSort),
            "refactor" => Ok(Self::Refactor),
            _ => Err(TextError(format!(
                "failed parsing \"{}\" as ChallengeStatus",
                s
            ))),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ChallengeActionEntry {
    UncompletableMinutes(Option<u64>), // None -> uses repetitions (%r)

    //das mit de trap isch mal es konzept, ich säg mal bitte nonig :)
    Trap {
        stuck_minutes: Option<u64>, // None -> uses repetitions (%r)
        catcher_message: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ChallengeSet {
    pub name: String,
    pub id: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, partially::Partial)]
#[partially(derive(Clone, Debug))]
pub struct RawChallenge {
    pub kind: ChallengeType,
    pub sets: Vec<ChallengeSet>,
    pub status: ChallengeStatus,
    pub title: Option<String>,
    pub description: Option<String>,
    pub random_place: Option<RandomPlaceType>,
    pub place: Option<String>,
    pub comment: String,
    pub kaffskala: Option<u8>,
    pub grade: Option<u8>,
    pub zone: Vec<Zone>,
    pub sectors: Vec<Sector>,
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
    pub translated_titles: std::collections::HashMap<String, String>,
    pub translated_descriptions: std::collections::HashMap<String, String>,
    pub action: Option<ChallengeActionEntry>,
    pub last_edit: chrono::DateTime<chrono::Local>,
    pub id: Option<u64>,
}

impl From<RawChallenge> for InputChallenge {
    fn from(challenge: RawChallenge) -> Self {
        InputChallenge {
            kind: challenge.kind,
            sets: challenge.sets.iter().map(|s| s.id).collect(),
            status: challenge.status,
            title: challenge.title,
            description: challenge.description,
            random_place: challenge.random_place,
            place: challenge.place,
            comment: challenge.comment,
            kaffskala: challenge.kaffskala,
            grade: challenge.grade,
            zone: challenge.zone.iter().map(|z| z.id).collect(),
            sectors: challenge.sectors.iter().map(|s| s.id).collect(),
            bias_sat: challenge.bias_sat,
            bias_sun: challenge.bias_sun,
            walking_time: challenge.walking_time,
            stationary_time: challenge.stationary_time,
            additional_points: challenge.additional_points,
            repetitions: challenge.repetitions,
            points_per_rep: challenge.points_per_rep,
            station_distance: challenge.station_distance,
            time_to_hb: challenge.time_to_hb,
            departures: challenge.departures,
            dead_end: challenge.dead_end,
            no_disembark: challenge.no_disembark,
            fixed: challenge.fixed,
            in_perimeter_override: challenge.in_perimeter_override,
            translated_titles: challenge.translated_titles,
            translated_descriptions: challenge.translated_descriptions,
            action: challenge.action,
            id: challenge.id,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, partially::Partial)]
#[partially(derive(Clone, Debug))]
pub struct InputChallenge {
    pub kind: ChallengeType,
    pub sets: Vec<u64>,
    pub status: ChallengeStatus,
    pub title: Option<String>,
    pub description: Option<String>,
    pub random_place: Option<RandomPlaceType>,
    pub place: Option<String>,
    pub comment: String,
    pub kaffskala: Option<u8>,
    pub grade: Option<u8>,
    pub zone: Vec<u64>,
    pub sectors: Vec<u64>,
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
    pub translated_titles: std::collections::HashMap<String, String>,
    pub translated_descriptions: std::collections::HashMap<String, String>,
    pub action: Option<ChallengeActionEntry>,
    pub id: Option<u64>,
}

impl InputChallenge {
    pub fn check_validity(&self) -> Result<(), TextError> {
        if matches!(self.status, ChallengeStatus::ToSort) {
            return Ok(());
        }
        if self.sets.is_empty() {
            return Err("has no challenge sets".into());
        }
        use ChallengeType::*;
        if matches!(self.kind, Kaff | ZKaff) && self.place.is_none() {
            return Err(TextError(String::from(
                "is Kaff or ZKaff, but doesn't have place",
            )));
        };
        if matches!(self.kind, Kaff | Ortsspezifisch) && self.random_place.is_none() {
            if self.kaffskala.is_none() {
                return Err(
                    "is Kaff or Ortsspezifisch without random place, but doesn't have kaffskala"
                        .into(),
                );
            }
            if self.grade.is_none() {
                return Err(
                    "is Kaff or Ortsspezifisch without random place, but doesn't have grade".into(),
                );
            }
            if self.zone.is_empty() {
                return Err(
                    "is Kaff or Ortsspezifisch without random place, but doesn't have zone".into(),
                );
            }
        }
        if matches!(self.kind, ZKaff) {
            if self.station_distance == 0 {
                return Err("is ZKaff, but station distance is 0".into());
            }
            if self.time_to_hb == 0 {
                return Err("is ZKaff, but time to HB is 0".into());
            }
        }
        if !matches!(self.kind, Kaff | ZKaff) {
            if self.description.is_none() {
                return Err("is neither Kaff nor ZKaff, but has no description".into());
            }
            if self.title.is_none() {
                return Err("is neither Kaff nor ZKaff, but has no title".into());
            }
        }
        if !matches!(self.kind, Ortsspezifisch) && self.random_place.is_some() {
            return Err("has random place, but is not ortsspezifisch".into());
        }
        Ok(())
    }

    pub fn is_valid(&self) -> bool {
        self.check_validity().is_ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Zone {
    pub zone: u64,
    pub num_conn_zones: u64,
    pub num_connections: u64,
    pub train_through: bool,
    pub mongus: bool,
    pub s_bahn_zone: bool,
    pub zoneable: bool,
    pub minutes_to: std::collections::HashMap<u64, u64>,
    pub close_sectors: Vec<Sector>,
    pub id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sector {
    pub name: char,
    pub neighbours: Vec<u64>,
    pub id: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Team {
    pub role: TeamRole,
    pub name: String,
    pub picture_id: Option<u64>,
    pub id: usize,
    pub colour: Colour,
    pub bounty: u64,
    pub points: u64,
    pub players: Vec<Player>,
    pub challenges: Vec<Challenge>,
    pub completed_challenges: Vec<CompletedChallenge>,
    pub location: Option<DetailedLocation>,
    pub grace_period_end: Option<Timestamp>,
    pub period_id: usize,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Player {
    pub name: String,
    pub id: u64,
    pub session: Option<u64>,
    pub picture_id: Option<u64>,
    pub phone_number: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Challenge {
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub translated_titles: HashMap<String, String>,
    #[serde(default)]
    pub translated_descriptions: HashMap<String, String>,
    pub points: u64,
    pub id: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CompletedChallenge {
    pub title: String,
    pub description: String,
    pub translated_titles: HashMap<String, String>,
    pub translated_descriptions: HashMap<String, String>,
    pub points: u64,
    pub time: DayTimestamp,
    pub picture_ids: Vec<u64>,
    pub not_completed: Vec<Challenge>,
    pub id: u64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug)]
pub enum Mode {
    Traditional,
    Gfrorefurz,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Game {
    pub name: String,
    pub date: chrono::NaiveDate,
    pub mode: Mode,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum Event {
    Catch {
        /// the id of the catcher team
        catcher_id: usize,
        /// the id of the caught team
        caught_id: usize,
        /// the bounty transferred during the catch
        bounty: u64,
        /// the time the catch occurred at
        time: DayTimestamp,
        /// the ids of the pictures associated with the catch
        picture_ids: Vec<u64>,
        /// the location the catch occurred at
        location: MinimalLocation,
        /// the challenges the caught team couldn't complete
        not_completed: Vec<Challenge>,
    },
    Complete {
        challenge: Challenge,
        not_completed: Vec<Challenge>,
        completer_id: usize,
        time: DayTimestamp,
        picture_ids: Vec<u64>,
        location: MinimalLocation,
    },
}

impl PartialEq for Event {
    fn eq(&self, other: &Self) -> bool {
        let my_time = match self {
            Event::Catch {
                catcher_id: _,
                caught_id: _,
                bounty: _,
                picture_ids: _,
                time,
                location: _,
                not_completed: _,
            } => time,
            Event::Complete {
                challenge: _,
                completer_id: _,
                picture_ids: _,
                not_completed: _,
                time,
                location: _,
            } => time,
        };
        let other_time = match other {
            Event::Catch {
                catcher_id: _,
                caught_id: _,
                bounty: _,
                picture_ids: _,
                time,
                location: _,
                not_completed: _,
            } => time,
            Event::Complete {
                challenge: _,
                not_completed: _,
                completer_id: _,
                picture_ids: _,
                time,
                location: _,
            } => time,
        };
        my_time.eq(other_time)
    }
}

impl Eq for Event {}

impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Event {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let my_time = match self {
            Event::Catch {
                catcher_id: _,
                caught_id: _,
                bounty: _,
                picture_ids: _,
                time,
                location: _,
                not_completed: _,
            } => time,
            Event::Complete {
                challenge: _,
                not_completed: _,
                completer_id: _,
                picture_ids: _,
                time,
                location: _,
            } => time,
        };
        let other_time = match other {
            Event::Catch {
                catcher_id: _,
                caught_id: _,
                bounty: _,
                picture_ids: _,
                time,
                location: _,
                not_completed: _,
            } => time,
            Event::Complete {
                not_completed: _,
                challenge: _,
                completer_id: _,
                picture_ids: _,
                time,
                location: _,
            } => time,
        };
        my_time.cmp(other_time)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PastGameInfo {
    pub name: String,
    pub date: chrono::NaiveDate,
    pub id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PastGame {
    pub start_time: Timestamp,
    pub end_time: Timestamp,
    pub mode: Mode,
    pub teams: Vec<Team>,
    pub events: Vec<Event>,
    pub id: u64,
}
