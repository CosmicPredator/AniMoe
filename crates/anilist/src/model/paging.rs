//! Pagination primitives.
//!
//! `total` and `lastPage` from `PageInfo` are not guaranteed accurate by the
//! API; only `hasNextPage` drives pagination logic.

use serde::{Deserialize, Serialize};

/// A single page request. `per_page` is clamped to the documented `Page`
/// maximum of 50.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub page: u32,
    pub per_page: u32,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            page: 1,
            per_page: 25,
        }
    }
}

impl Page {
    /// Creates a page request, clamping `page >= 1` and `per_page` to 1..=50.
    pub fn new(page: u32, per_page: u32) -> Self {
        Self {
            page: page.max(1),
            per_page: per_page.clamp(1, 50),
        }
    }

    /// The following page.
    pub fn next(&self) -> Self {
        Self {
            page: self.page + 1,
            per_page: self.per_page,
        }
    }
}

/// A page of results. `has_next` comes only from `pageInfo.hasNextPage`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paged<T> {
    pub items: T,
    pub page: u32,
    pub per_page: u32,
    pub has_next: bool,
}

impl<T> Paged<T> {
    /// The next page request, or `None` when this is the last page.
    pub fn next_request(&self) -> Option<Page> {
        if self.has_next {
            Some(Page {
                page: self.page + 1,
                per_page: self.per_page,
            })
        } else {
            None
        }
    }
}
