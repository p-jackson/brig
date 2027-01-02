use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use sqlx::{AssertSqlSafe, SqlitePool, query_as, query_scalar};

const BETWEEN: char = '\u{1f}';

pub type Record<'a> = BTreeMap<&'a str, &'a str>;

pub struct Tables {
    columns: BTreeMap<String, Vec<String>>,
    everything: String,
}

#[derive(Default, PartialEq, Eq)]
pub struct Rows(BTreeMap<(String, String), String>);

#[derive(Debug)]
pub struct Difference<'a> {
    pub table: &'a str,
    pub row: Record<'a>,
    pub is_new: bool,
    pub columns: Vec<&'a str>,
}

impl Tables {
    pub async fn of(pool: &SqlitePool) -> Self {
        let names: Vec<String> = query_scalar(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        let joined = |columns: &[&str]| {
            let quoted: Vec<_> = columns.iter().map(|it| format!("quote({it})")).collect();
            quoted.join("||char(31)||")
        };
        let mut selects = vec![];
        let mut columns_of = BTreeMap::new();
        for name in names {
            let columns: Vec<(String, i64)> =
                query_as("SELECT name, pk FROM pragma_table_info(?1) ORDER BY cid")
                    .bind(&name)
                    .fetch_all(pool)
                    .await
                    .unwrap();
            let all: Vec<_> = columns.iter().map(|(column, _)| &**column).collect();
            let key = columns.iter().filter(|(_, position)| *position > 0);
            let key: Vec<_> = key.map(|(column, _)| &**column).collect();
            let (key, all) = (joined(&key), joined(&all));
            selects.push(format!("SELECT '{name}', {key}, {all} FROM {name}"));
            columns_of.insert(name, columns.into_iter().map(|(it, _)| it).collect());
        }
        Self {
            columns: columns_of,
            everything: selects.join(" UNION ALL "),
        }
    }

    pub async fn rows(&self, pool: &SqlitePool) -> Rows {
        let everything = AssertSqlSafe(self.everything.clone());
        let rows: Vec<(String, String, String)> =
            query_as(everything).fetch_all(pool).await.unwrap();
        let count = rows.len();
        let rows = rows
            .into_iter()
            .map(|(table, key, row)| ((table, key), row));
        let rows = Rows(rows.collect());
        assert_eq!(rows.0.len(), count);
        rows
    }

    fn record<'a>(&'a self, table: &str, row: &'a str) -> Record<'a> {
        let columns = self.columns[table].iter().map(|column| &**column);
        columns.zip(row.split(BETWEEN)).collect()
    }

    pub fn row<'a>(&'a self, rows: &'a Rows, table: &str, id: &str) -> Record<'a> {
        self.record(table, &rows.0[&(table.to_owned(), id.to_owned())])
    }

    pub fn differences<'a>(&'a self, before: &'a Rows, after: &'a Rows) -> Vec<Difference<'a>> {
        for ((table, key), row) in &before.0 {
            let is_kept = after.0.contains_key(&(table.clone(), key.clone()));
            assert!(is_kept, "a call deleted from {table}: {row}");
        }
        let mut differences = vec![];
        for (key, row) in &after.0 {
            let old = before.0.get(key);
            if old == Some(row) {
                continue;
            }
            let row = self.record(&key.0, row);
            let old = old.map(|old| self.record(&key.0, old));
            let columns = row
                .iter()
                .filter(|(column, value)| old.as_ref().is_none_or(|old| old[*column] != **value));
            differences.push(Difference {
                table: &key.0,
                columns: columns.map(|(column, _)| *column).collect(),
                is_new: old.is_none(),
                row,
            });
        }
        differences
    }
}

pub type Files = BTreeMap<String, Vec<u8>>;

pub fn files(root: &Path, directory: &Path, found: &mut Files) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        let name = path.strip_prefix(root).unwrap().display().to_string();
        if name.ends_with(".git/objects") {
            continue;
        }
        if path.is_dir() {
            files(root, &path, found);
        } else {
            found.insert(name, fs::read(&path).unwrap());
        }
    }
}

pub fn changed_files(before: &Files, after: &Files) -> Vec<String> {
    let names = before.keys().chain(after.keys());
    let changed = names.filter(|name| before.get(*name) != after.get(*name));
    changed.cloned().collect()
}
