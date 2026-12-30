//! Character and staff models for search cards and detail pages.
//!
//! The card models (`CharacterSummary`, `StaffSummary`) are the compact
//! selection used by search results and favourites; the detail models
//! (`Character`, `Staff`) carry the full profile plus their media credits.
//! Every optional wire field degrades to `None`/an empty list so partial
//! selections never fail deserialization.

use serde::{Deserialize, Serialize};

use crate::model::date::FuzzyDate;
use crate::model::ids::{CharacterId, StaffId};
use crate::model::media::{
    CharacterImage, CharacterName, CharacterRole, Media, StaffImage, StaffName,
};

/// Compact character card used in search results and profile favourites.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterSummary {
    pub id: CharacterId,
    #[serde(default)]
    pub name: CharacterName,
    #[serde(default)]
    pub image: CharacterImage,
    #[serde(default)]
    pub favourites: Option<u32>,
    #[serde(default)]
    pub site_url: String,
}

/// One media appearance of a character, with its role and voice actors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterMediaCredit {
    #[serde(default)]
    pub character_role: CharacterRole,
    pub media: Media,
    /// Japanese voice actors (`voiceActors(language: JAPANESE)`).
    #[serde(default)]
    pub voice_actors: Vec<StaffSummary>,
    /// English dub voice actors (`voiceActors(language: ENGLISH)`).
    #[serde(default)]
    pub english_voice_actors: Vec<StaffSummary>,
}

/// A character detail page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Character {
    pub id: CharacterId,
    #[serde(default)]
    pub name: CharacterName,
    #[serde(default)]
    pub image: CharacterImage,
    /// Markdown (queried with `asHtml: false`).
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub date_of_birth: Option<FuzzyDate>,
    /// The API models character age as a free-form string.
    #[serde(default)]
    pub age: Option<String>,
    #[serde(default)]
    pub blood_type: Option<String>,
    #[serde(default)]
    pub favourites: Option<u32>,
    #[serde(default)]
    pub site_url: String,
    #[serde(default)]
    pub is_favourite: bool,
    /// Media appearances, sorted by popularity by the detail query.
    #[serde(default)]
    pub media: Vec<CharacterMediaCredit>,
}

/// Compact staff card used in search results, favourites and character casts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaffSummary {
    pub id: StaffId,
    #[serde(default)]
    pub name: StaffName,
    #[serde(default)]
    pub image: StaffImage,
    #[serde(default)]
    pub language_v2: Option<String>,
    #[serde(default)]
    pub primary_occupations: Vec<String>,
    #[serde(default)]
    pub favourites: Option<u32>,
    #[serde(default)]
    pub site_url: String,
}

/// One media credit of a staff member.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaffMediaCredit {
    /// Free-text production role, e.g. "Original Creator" or "Director".
    #[serde(default)]
    pub staff_role: Option<String>,
    pub media: Media,
}

/// One character credit of a staff member (voice acting).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaffCharacterCredit {
    #[serde(default)]
    pub character_role: CharacterRole,
    pub character: CharacterSummary,
}

/// A staff detail page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Staff {
    pub id: StaffId,
    #[serde(default)]
    pub name: StaffName,
    /// Primary language of the staff member, e.g. "Japanese".
    #[serde(default)]
    pub language_v2: Option<String>,
    #[serde(default)]
    pub image: StaffImage,
    /// Markdown (queried with `asHtml: false`).
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub primary_occupations: Vec<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub date_of_birth: Option<FuzzyDate>,
    #[serde(default)]
    pub date_of_death: Option<FuzzyDate>,
    #[serde(default)]
    pub age: Option<u32>,
    /// `[startYear, endYear]` (the second value is absent while active).
    #[serde(default)]
    pub years_active: Vec<i32>,
    #[serde(default)]
    pub home_town: Option<String>,
    #[serde(default)]
    pub blood_type: Option<String>,
    #[serde(default)]
    pub favourites: Option<u32>,
    #[serde(default)]
    pub site_url: String,
    #[serde(default)]
    pub is_favourite: bool,
    /// Media the staff member worked on (production credits).
    #[serde(default)]
    pub staff_media: Vec<StaffMediaCredit>,
    /// Characters the staff member voiced.
    #[serde(default)]
    pub character_credits: Vec<StaffCharacterCredit>,
}
