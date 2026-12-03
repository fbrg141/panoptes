//! Feature flags the user switched in Labs, one row per flag that was ever
//! set. A flag with no row keeps its compiled default, so a store written
//! before a flag existed says nothing about it, and turning a flag off
//! removes nothing the feature wrote: its data stays readable.

use anyhow::bail;

use super::Store;
use crate::features::Feature;

impl Store {
    /// Every stored flag, in name order. Rows written by a newer build are
    /// returned too, so the resolver can report and ignore them rather than
    /// this layer dropping a row it does not understand.
    pub(crate) fn stored_features(&self) -> anyhow::Result<Vec<(String, bool)>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT name, enabled FROM features ORDER BY name")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Remembers one flag's value. A name this build does not know is refused
    /// rather than written, so a typo never sits in the table looking like a
    /// flag.
    pub(crate) fn set_feature(&self, name: &str, enabled: bool) -> anyhow::Result<()> {
        if Feature::from_name(name).is_none() {
            bail!("`{name}` is not a Panoptes feature flag");
        }
        self.conn.execute(
            "INSERT INTO features (name, enabled) VALUES (?1, ?2)
             ON CONFLICT (name) DO UPDATE SET enabled = excluded.enabled",
            rusqlite::params![name, enabled],
        )?;
        Ok(())
    }
}
