//! Wire structs for character/staff search, detail and user search pages.

use serde::Deserialize;

use super::activity::WireUserSummary;
use super::media::{
    WireCharacterImage, WireCharacterName, WireCharacterRole, WireMedia, WirePageInfo,
    WireStaffImage, WireStaffName,
};
use super::scalar::WireFuzzyDate;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterSummary {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireCharacterName>,
    #[serde(default)]
    pub image: Option<WireCharacterImage>,
    #[serde(default)]
    pub favourites: Option<i64>,
    #[serde(default)]
    pub site_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffSummary {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireStaffName>,
    #[serde(default)]
    pub image: Option<WireStaffImage>,
    #[serde(default)]
    pub language_v2: Option<String>,
    #[serde(default)]
    pub primary_occupations: Option<Vec<String>>,
    #[serde(default)]
    pub favourites: Option<i64>,
    #[serde(default)]
    pub site_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacter {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireCharacterName>,
    #[serde(default)]
    pub image: Option<WireCharacterImage>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub date_of_birth: Option<WireFuzzyDate>,
    #[serde(default)]
    pub age: Option<String>,
    #[serde(default)]
    pub blood_type: Option<String>,
    #[serde(default)]
    pub favourites: Option<i64>,
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub is_favourite: Option<bool>,
    #[serde(default)]
    pub media: Option<WireCharacterMediaConnection>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterMediaConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireCharacterMediaEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterMediaEdge {
    #[serde(default)]
    pub character_role: Option<WireCharacterRole>,
    #[serde(default)]
    pub voice_actors: Option<Vec<WireStaffSummary>>,
    #[serde(default)]
    pub english_voice_actors: Option<Vec<WireStaffSummary>>,
    #[serde(default)]
    pub node: Option<WireMedia>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaff {
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<WireStaffName>,
    #[serde(default)]
    pub language_v2: Option<String>,
    #[serde(default)]
    pub image: Option<WireStaffImage>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub primary_occupations: Option<Vec<String>>,
    #[serde(default)]
    pub gender: Option<String>,
    #[serde(default)]
    pub date_of_birth: Option<WireFuzzyDate>,
    #[serde(default)]
    pub date_of_death: Option<WireFuzzyDate>,
    #[serde(default)]
    pub age: Option<i64>,
    #[serde(default)]
    pub years_active: Option<Vec<i64>>,
    #[serde(default)]
    pub home_town: Option<String>,
    #[serde(default)]
    pub blood_type: Option<String>,
    #[serde(default)]
    pub favourites: Option<i64>,
    #[serde(default)]
    pub site_url: Option<String>,
    #[serde(default)]
    pub is_favourite: Option<bool>,
    #[serde(default)]
    pub staff_media: Option<WireStaffMediaConnection>,
    #[serde(default)]
    pub characters: Option<WireStaffCharacterConnection>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffMediaConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireStaffMediaEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffMediaEdge {
    #[serde(default)]
    pub staff_role: Option<String>,
    #[serde(default)]
    pub node: Option<WireMedia>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffCharacterConnection {
    #[serde(default)]
    pub edges: Option<Vec<WireStaffCharacterEdge>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffCharacterEdge {
    /// The wire field is `role` on `CharacterEdge` (the `Staff.characters`
    /// connection), unlike `MediaEdge.characterRole` on `Character.media`.
    #[serde(default)]
    pub role: Option<WireCharacterRole>,
    #[serde(default)]
    pub node: Option<WireCharacterSummary>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterResponse {
    #[serde(rename = "Character", default)]
    pub character: Option<WireCharacter>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffResponse {
    #[serde(rename = "Staff", default)]
    pub staff: Option<WireStaff>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireCharacterPageBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireCharacterPageBlock {
    #[serde(default)]
    pub page_info: Option<WirePageInfo>,
    #[serde(default)]
    pub characters: Option<Vec<WireCharacterSummary>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireStaffPageBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireStaffPageBlock {
    #[serde(default)]
    pub page_info: Option<WirePageInfo>,
    #[serde(default)]
    pub staff: Option<Vec<WireStaffSummary>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserPage {
    #[serde(rename = "Page", default)]
    pub page: Option<WireUserPageBlock>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WireUserPageBlock {
    #[serde(default)]
    pub page_info: Option<WirePageInfo>,
    #[serde(default)]
    pub users: Option<Vec<WireUserSummary>>,
}
