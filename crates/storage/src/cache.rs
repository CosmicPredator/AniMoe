//! `CacheStore` — access to `cache.sqlite`: reconstructible data that is
//! rewritten after every successful load.
//!
//! Writes to every cache table are **last-load-wins**: a row is only
//! overwritten when its `saved_at` (or, for `airing`, its `fetched_at`) is at
//! least as new as the stored one, so a slow stale answer can never clobber
//! a newer one (`docs/database-schema.md` §2).

use std::path::Path;

use rusqlite::{OptionalExtension, params};

use crate::pool::Pool;
use crate::rows::{ActivityRow, AiringRow, MediaPageRow, MediaRow, NotificationRow, ViewerRow};
use crate::schema;

/// Store for `cache.sqlite`.
#[derive(Clone)]
pub struct CacheStore {
    pool: Pool,
}

impl CacheStore {
    pub(crate) fn open(path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            pool: Pool::new(path, schema::CACHE_SCHEMA),
        })
    }

    /// The underlying connection pool.
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    /// Reads one cached media row by AniList id. The caller decides TTL.
    pub fn get_media(&self, media_id: i64) -> anyhow::Result<Option<MediaRow>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT media_id, kind, title_json, payload_json, fields_hash, saved_at, expires_at
                 FROM media WHERE media_id = ?1",
                params![media_id],
                |row| {
                    Ok(MediaRow {
                        media_id: row.get(0)?,
                        kind: row.get(1)?,
                        title_json: row.get(2)?,
                        payload_json: row.get(3)?,
                        fields_hash: row.get(4)?,
                        saved_at: row.get(5)?,
                        expires_at: row.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Last-load-wins upsert keyed by `media_id`.
    pub fn put_media(&self, row: &MediaRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO media
                 (media_id, kind, title_json, payload_json, fields_hash, saved_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(media_id) DO UPDATE SET
                 kind = excluded.kind,
                 title_json = excluded.title_json,
                 payload_json = excluded.payload_json,
                 fields_hash = excluded.fields_hash,
                 saved_at = excluded.saved_at,
                 expires_at = excluded.expires_at
             WHERE excluded.saved_at >= media.saved_at",
            params![
                row.media_id,
                row.kind,
                row.title_json,
                row.payload_json,
                row.fields_hash,
                row.saved_at,
                row.expires_at,
            ],
        )?;
        Ok(())
    }

    /// Reads one cached list page by canonical cache key. The caller decides TTL.
    pub fn get_media_page(&self, cache_key: &str) -> anyhow::Result<Option<MediaPageRow>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT cache_key, media_ids, total_pages, saved_at, expires_at
                 FROM media_pages WHERE cache_key = ?1",
                params![cache_key],
                |row| {
                    Ok(MediaPageRow {
                        cache_key: row.get(0)?,
                        media_ids: row.get(1)?,
                        total_pages: row.get(2)?,
                        saved_at: row.get(3)?,
                        expires_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Last-load-wins upsert keyed by `cache_key`.
    pub fn put_media_page(&self, row: &MediaPageRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO media_pages (cache_key, media_ids, total_pages, saved_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(cache_key) DO UPDATE SET
                 media_ids = excluded.media_ids,
                 total_pages = excluded.total_pages,
                 saved_at = excluded.saved_at,
                 expires_at = excluded.expires_at
             WHERE excluded.saved_at >= media_pages.saved_at",
            params![
                row.cache_key,
                row.media_ids,
                row.total_pages,
                row.saved_at,
                row.expires_at,
            ],
        )?;
        Ok(())
    }

    /// Reads one cached viewer by user id. The caller decides TTL.
    pub fn get_viewer(&self, user_id: i64) -> anyhow::Result<Option<ViewerRow>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT user_id, payload_json, saved_at
                 FROM viewer_cache WHERE user_id = ?1",
                params![user_id],
                |row| {
                    Ok(ViewerRow {
                        user_id: row.get(0)?,
                        payload_json: row.get(1)?,
                        saved_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Last-load-wins upsert keyed by `user_id`.
    pub fn put_viewer(&self, row: &ViewerRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO viewer_cache (user_id, payload_json, saved_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(user_id) DO UPDATE SET
                 payload_json = excluded.payload_json,
                 saved_at = excluded.saved_at
             WHERE excluded.saved_at >= viewer_cache.saved_at",
            params![row.user_id, row.payload_json, row.saved_at],
        )?;
        Ok(())
    }

    /// All cached airing rows for one media, ordered by episode.
    pub fn get_airing(&self, media_id: i64) -> anyhow::Result<Vec<AiringRow>> {
        let lease = self.pool.checkout()?;
        let mut stmt = lease.prepare(
            "SELECT media_id, episode, airing_at, countdown, fetched_at
             FROM airing WHERE media_id = ?1 ORDER BY episode",
        )?;
        let rows = stmt
            .query_map(params![media_id], |row| {
                Ok(AiringRow {
                    media_id: row.get(0)?,
                    episode: row.get(1)?,
                    airing_at: row.get(2)?,
                    countdown: row.get(3)?,
                    fetched_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        Ok(rows)
    }

    /// Upsert keyed by the `(media_id, episode)` composite primary key,
    /// last-load-wins on `fetched_at`: a slow stale answer never clobbers a
    /// newer schedule (`docs/database-schema.md` §2).
    pub fn put_airing(&self, row: &AiringRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO airing (media_id, episode, airing_at, countdown, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(media_id, episode) DO UPDATE SET
                 airing_at = excluded.airing_at,
                 countdown = excluded.countdown,
                 fetched_at = excluded.fetched_at
             WHERE excluded.fetched_at >= airing.fetched_at",
            params![
                row.media_id,
                row.episode,
                row.airing_at,
                row.countdown,
                row.fetched_at,
            ],
        )?;
        Ok(())
    }

    /// All cached notifications, newest first.
    pub fn get_notifications(&self) -> anyhow::Result<Vec<NotificationRow>> {
        let lease = self.pool.checkout()?;
        let mut stmt = lease.prepare(
            "SELECT notification_id, kind, payload_json, read_at, saved_at
             FROM notifications_cache ORDER BY notification_id DESC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(NotificationRow {
                    notification_id: row.get(0)?,
                    kind: row.get(1)?,
                    payload_json: row.get(2)?,
                    read_at: row.get(3)?,
                    saved_at: row.get(4)?,
                })
            })?
            .collect::<Result<Vec<_>, rusqlite::Error>>()?;
        Ok(rows)
    }

    /// Upsert keyed by `notification_id`; `read_at` mirrors local read state.
    /// Last-load-wins on `saved_at` (`docs/database-schema.md` §2).
    pub fn put_notification(&self, row: &NotificationRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO notifications_cache
                 (notification_id, kind, payload_json, read_at, saved_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(notification_id) DO UPDATE SET
                 kind = excluded.kind,
                 payload_json = excluded.payload_json,
                 read_at = excluded.read_at,
                 saved_at = excluded.saved_at
             WHERE excluded.saved_at >= notifications_cache.saved_at",
            params![
                row.notification_id,
                row.kind,
                row.payload_json,
                row.read_at,
                row.saved_at,
            ],
        )?;
        Ok(())
    }

    /// Reads one cached activity item by id.
    pub fn get_activity(&self, activity_id: i64) -> anyhow::Result<Option<ActivityRow>> {
        let lease = self.pool.checkout()?;
        lease
            .query_row(
                "SELECT activity_id, payload_json, saved_at
                 FROM activity_cache WHERE activity_id = ?1",
                params![activity_id],
                |row| {
                    Ok(ActivityRow {
                        activity_id: row.get(0)?,
                        payload_json: row.get(1)?,
                        saved_at: row.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// Upsert keyed by `activity_id`, last-load-wins on `saved_at`
    /// (`docs/database-schema.md` §2).
    pub fn put_activity(&self, row: &ActivityRow) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute(
            "INSERT INTO activity_cache (activity_id, payload_json, saved_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(activity_id) DO UPDATE SET
                 payload_json = excluded.payload_json,
                 saved_at = excluded.saved_at
             WHERE excluded.saved_at >= activity_cache.saved_at",
            params![row.activity_id, row.payload_json, row.saved_at],
        )?;
        Ok(())
    }

    /// Deletes expired rows (`expires_at < now`) from the tables that have an
    /// expiry column — `media` and `media_pages`. Returns the number of rows
    /// removed. Part of the launch + 6-hour maintenance cadence
    /// (`docs/database-schema.md` §9).
    pub fn prune_expired(&self, now: i64) -> anyhow::Result<usize> {
        let lease = self.pool.checkout()?;
        let media = lease.execute("DELETE FROM media WHERE expires_at < ?1", params![now])?;
        let pages = lease.execute(
            "DELETE FROM media_pages WHERE expires_at < ?1",
            params![now],
        )?;
        Ok(media + pages)
    }

    /// Sign-out invalidation: removes viewer, notifications, and activity rows.
    /// Media/page caches survive so other accounts keep their warm cache.
    pub fn clear_viewer_data(&self) -> anyhow::Result<()> {
        let lease = self.pool.checkout()?;
        lease.execute_batch(concat!(
            "DELETE FROM viewer_cache;",
            "DELETE FROM notifications_cache;",
            "DELETE FROM activity_cache;",
        ))?;
        Ok(())
    }
}
