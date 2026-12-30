use std::collections::{BTreeMap, BTreeSet, HashMap};

use brig_domain::TaskId;
use sqlx::query;
use sqlx::sqlite::SqliteConnection;
use sqlx::types::Json;

use crate::DependenciesNotInLine;

type Edges = HashMap<i64, Vec<i64>>;

pub struct PullRequestDependencies {
    of_one_repository: BTreeMap<(i64, i64, String), Vec<i64>>,
    edges: Edges,
}

impl PullRequestDependencies {
    pub async fn read(
        connection: &mut SqliteConnection,
        tasks: &[TaskId],
    ) -> Result<Self, sqlx::Error> {
        let tasks = Json(tasks.iter().map(|task| task.0).collect::<Vec<_>>());
        let rows = query!(
            "SELECT task_id, dependency_id, repositories.id AS repository_id,
                 repositories.name AS repository
             FROM task_dependencies
                 JOIN tasks ON tasks.id = dependency_id
                 JOIN repositories ON repositories.id = tasks.repository_id
             WHERE task_id IN (SELECT value FROM json_each(?1)) AND tasks.kind = 'pull-request'
             ORDER BY dependency_id",
            tasks
        )
        .fetch_all(&mut *connection)
        .await?;
        let mut of_one_repository = BTreeMap::<_, Vec<_>>::new();
        for row in rows {
            let of_one = (row.task_id, row.repository_id, row.repository);
            let dependencies = of_one_repository.entry(of_one);
            dependencies.or_default().push(row.dependency_id);
        }
        of_one_repository.retain(|_, dependencies| dependencies.len() > 1);
        let from = of_one_repository.values().flatten().copied().collect();
        let edges = edges_below(connection, from).await?;
        Ok(Self {
            of_one_repository,
            edges,
        })
    }

    pub fn not_in_line(self) -> Vec<DependenciesNotInLine> {
        let needs = Needs::among(self.of_one_repository.values().flatten(), &self.edges);
        let found = self.of_one_repository.into_iter();
        let found = found.map(|((task, _, repository), all)| {
            let is_beside_another = |&id: &i64| {
                all.iter()
                    .any(|&other| !needs.has(id, other) && !needs.has(other, id))
            };
            let dependencies = all.iter().copied().filter(is_beside_another);
            DependenciesNotInLine {
                task: TaskId(task),
                repository,
                dependencies: dependencies.map(TaskId).collect(),
            }
        });
        found
            .filter(|found| !found.dependencies.is_empty())
            .collect()
    }
}

async fn edges_below(
    connection: &mut SqliteConnection,
    from: BTreeSet<i64>,
) -> Result<Edges, sqlx::Error> {
    let mut edges = Edges::new();
    if from.is_empty() {
        return Ok(edges);
    }
    let from = Json(from);
    let rows = query!(
        r#"WITH RECURSIVE needed (id) AS (
               SELECT value FROM json_each(?1)
               UNION
               SELECT dependency_id FROM needed JOIN task_dependencies ON task_id = needed.id
           )
           SELECT task_id, dependency_id
           FROM needed JOIN task_dependencies ON task_id = needed.id"#,
        from
    )
    .fetch_all(connection)
    .await?;
    for row in rows {
        edges
            .entry(row.task_id)
            .or_default()
            .push(row.dependency_id);
    }
    Ok(edges)
}

struct Needs {
    bits: HashMap<i64, usize>,
    needed: HashMap<i64, Vec<u64>>,
}

impl Needs {
    fn among<'a>(tasks: impl Iterator<Item = &'a i64>, edges: &Edges) -> Self {
        let tasks: BTreeSet<_> = tasks.copied().collect();
        let words = tasks.len().div_ceil(64);
        let bits: HashMap<_, _> = tasks.iter().copied().zip(0..).collect();
        let mut needed = HashMap::<i64, Vec<u64>>::new();
        let mut to_visit: Vec<_> = tasks.into_iter().map(|task| (task, false)).collect();
        while let Some((task, are_dependencies_done)) = to_visit.pop() {
            if needed.contains_key(&task) {
                continue;
            }
            let dependencies = edges.get(&task).map_or(&[][..], Vec::as_slice);
            if !are_dependencies_done {
                to_visit.push((task, true));
                to_visit.extend(dependencies.iter().map(|&dependency| (dependency, false)));
                continue;
            }
            let mut all = vec![0; words];
            if let Some(bit) = bits.get(&task)
                && let Some(word) = all.get_mut(bit / 64)
            {
                *word |= 1 << (bit % 64);
            }
            for its in dependencies.iter().filter_map(|id| needed.get(id)) {
                for (word, more) in all.iter_mut().zip(its) {
                    *word |= more;
                }
            }
            needed.insert(task, all);
        }
        Self { bits, needed }
    }

    fn has(&self, task: i64, dependency: i64) -> bool {
        let Some(bit) = self.bits.get(&dependency) else {
            return false;
        };
        let word = self.needed.get(&task).and_then(|all| all.get(bit / 64));
        word.is_some_and(|word| word & (1 << (bit % 64)) != 0)
    }
}
