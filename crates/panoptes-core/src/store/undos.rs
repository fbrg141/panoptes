//! Durable undo records: what each undo or rewind changed, and the ref that
//! keeps the tree it came from reachable after the branch moved on. A record
//! outlives the turn it names, because a forgettable turn can still need its
//! undo restored.

use anyhow::{Context, bail};
use rusqlite::{Error as SqlError, OptionalExtension};
use serde::Serialize;

use super::{Lane, Store, now_ms};

/// Why a record exists: the user put one turn back, or the agent rewound to
/// an earlier turn and several were put back together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoKind {
    Undo,
    Rewind,
}

impl UndoKind {
    fn sql(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Rewind => "rewind",
        }
    }

    fn from_sql(value: &str) -> rusqlite::Result<Self> {
        match value {
            "undo" => Ok(Self::Undo),
            "rewind" => Ok(Self::Rewind),
            _ => Err(SqlError::InvalidColumnName("kind".into())),
        }
    }
}

/// Whether the change is in place or has been put back. A restored record
/// always carries the time it was restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoState {
    Applied,
    Restored,
}

impl UndoState {
    fn sql(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Restored => "restored",
        }
    }

    fn from_sql(value: &str) -> rusqlite::Result<Self> {
        match value {
            "applied" => Ok(Self::Applied),
            "restored" => Ok(Self::Restored),
            _ => Err(SqlError::InvalidColumnName("state".into())),
        }
    }
}

/// One recorded undo of one turn in one worktree. `pre_tree` is where that
/// turn started, `pre_ref` keeps it reachable, and `result_tree` is what the
/// undo itself left behind, which is what a restore merges later work into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUndo {
    pub id: i64,
    pub group_id: String,
    pub lane_id: i64,
    pub turn: u32,
    pub project_id: i64,
    pub kind: UndoKind,
    pub why: Option<String>,
    pub pre_tree: String,
    pub result_tree: String,
    pub pre_ref: String,
    pub state: UndoState,
    pub created_at: i64,
    pub restored_at: Option<i64>,
}

/// What the service knows when it records an undo. The store gives the record
/// its id and the ref that keeps `pre_tree` reachable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewUndo<'a> {
    /// Shared by every turn one undo or rewind changed.
    pub group_id: &'a str,
    pub lane_id: i64,
    pub turn: u32,
    pub project_id: i64,
    pub kind: UndoKind,
    /// The short reason an agent gave for a rewind; never prompt text, and
    /// stored as nothing when it is blank.
    pub why: Option<&'a str>,
    pub pre_tree: &'a str,
    pub result_tree: &'a str,
}

/// The refs that keep undo pre-trees reachable, beside the lane's branch and
/// its turn snapshots. The whole prefix goes when the lane is deleted.
pub(crate) fn undo_ref_prefix(lane: &Lane) -> String {
    format!("refs/panoptes/lanes/{}/undo/", lane.name)
}

pub(crate) fn undo_ref(lane: &Lane, id: i64) -> String {
    format!("{}{id}", undo_ref_prefix(lane))
}

impl Store {
    /// Records what one undo or rewind changed, one row per turn, and names
    /// the ref that will keep each pre-tree reachable. Rows come first, so an
    /// interrupted undo leaves records startup can account for instead of
    /// trees nothing explains.
    pub fn insert_undos(&self, rows: &[NewUndo<'_>]) -> anyhow::Result<Vec<TurnUndo>> {
        let first = rows
            .first()
            .context("An undo record needs at least one turn")?;
        if rows.iter().any(|row| row.group_id != first.group_id) {
            bail!("Undo records written together share one group");
        }
        if rows.iter().any(|row| row.lane_id != first.lane_id) {
            bail!("Undo records written together belong to one lane");
        }
        let lane = self.lane(first.lane_id)?;
        let tx = self.write()?;
        let start: i64 = tx.query_row(
            "SELECT COALESCE(MAX(id), 0) + 1 FROM turn_undos",
            [],
            |row| row.get(0),
        )?;
        for (offset, row) in rows.iter().enumerate() {
            let id = start + offset as i64;
            // A reason that says nothing is no reason; the column holds one
            // or a real sentence, never whitespace.
            let why = row.why.map(str::trim).filter(|why| !why.is_empty());
            tx.execute(
                "INSERT INTO turn_undos
                 (id, group_id, lane_id, turn, project_id, kind, why, pre_tree,
                  result_tree, pre_ref, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                rusqlite::params![
                    id,
                    row.group_id,
                    row.lane_id,
                    row.turn,
                    row.project_id,
                    row.kind.sql(),
                    why,
                    row.pre_tree,
                    row.result_tree,
                    undo_ref(&lane, id),
                    UndoState::Applied.sql(),
                    now_ms(),
                ],
            )?;
        }
        tx.commit()?;
        (start..start + rows.len() as i64)
            .map(|id| self.undo(id))
            .collect()
    }

    /// One recorded undo as it stands now, for restoring it or for checking
    /// that it still exists.
    pub fn undo(&self, id: i64) -> anyhow::Result<TurnUndo> {
        self.conn
            .query_row(
                "SELECT id, group_id, lane_id, turn, project_id, kind, why, pre_tree,
                        result_tree, pre_ref, state, created_at, restored_at
                 FROM turn_undos WHERE id = ?1",
                [id],
                undo_from_row,
            )
            .optional()?
            .context("That undo record no longer exists")
    }

    /// A lane's undo records, oldest first: what its turns changed and which
    /// of those changes are still in place.
    pub fn lane_undos(&self, lane_id: i64) -> anyhow::Result<Vec<TurnUndo>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, group_id, lane_id, turn, project_id, kind, why, pre_tree,
                    result_tree, pre_ref, state, created_at, restored_at
             FROM turn_undos WHERE lane_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map([lane_id], undo_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Records that what an undo removed is back. Restoring the same record
    /// twice is refused, because the tree it was merged into has moved on.
    pub fn mark_undo_restored(&self, id: i64) -> anyhow::Result<()> {
        let tx = self.write()?;
        let state: Option<String> = tx
            .query_row("SELECT state FROM turn_undos WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        let state = state.context("That undo record no longer exists")?;
        if state != UndoState::Applied.sql() {
            bail!("That undo has already been restored");
        }
        tx.execute(
            "UPDATE turn_undos SET state = ?2, restored_at = ?3 WHERE id = ?1",
            rusqlite::params![id, UndoState::Restored.sql(), now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Every ref an undo record owns, so startup keeps those and removes the
    /// rest of the lane's undo prefix.
    pub fn owned_undo_refs(&self) -> anyhow::Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached("SELECT pre_ref FROM turn_undos")?;
        let refs = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(refs)
    }
}

fn undo_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TurnUndo> {
    let kind: String = row.get(5)?;
    let state: String = row.get(10)?;
    Ok(TurnUndo {
        id: row.get(0)?,
        group_id: row.get(1)?,
        lane_id: row.get(2)?,
        turn: row.get(3)?,
        project_id: row.get(4)?,
        kind: UndoKind::from_sql(&kind)?,
        why: row.get(6)?,
        pre_tree: row.get(7)?,
        result_tree: row.get(8)?,
        pre_ref: row.get(9)?,
        state: UndoState::from_sql(&state)?,
        created_at: row.get(11)?,
        restored_at: row.get(12)?,
    })
}
