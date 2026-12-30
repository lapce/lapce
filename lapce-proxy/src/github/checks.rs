//! What became of the checks of a pull request's last commit.

use std::collections::HashMap;

use lapce_rpc::github::{Checks, GithubRepository, PullRequest};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::gh::{Answer, Gh};

/// How many it gives of one pull request.
const AT_MOST: usize = 100;

/// Of how many pull requests the checks are asked for in one question.
const IN_ONE: usize = 20;

const LAST_CHECKS: &str = "fragment LastChecks on PullRequest { number \
    commits(last: 1) { nodes { commit { statusCheckRollup { \
    contexts(first: 100) { totalCount nodes { __typename \
    ... on CheckRun { databaseId name status conclusion startedAt \
    checkSuite { id app { id } workflowRun { event workflow { id } } } } \
    ... on StatusContext { context state } } } } } } } }";

fn add(checks: &mut Checks, state: &str, count: usize) {
    match state {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => checks.passed += count,
        "CANCELLED" => checks.cancelled += count,
        "ERROR" | "FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED"
        | "STARTUP_FAILURE" => checks.failed += count,
        _ => checks.running += count,
    }
}

/// By the counts, which have each run of the commit, also one whose place a later one took.
pub(super) fn counted(commit: &Value) -> Checks {
    let contexts = &commit["commit"]["statusCheckRollup"]["contexts"];
    let lists = ["checkRunCountsByState", "statusContextCountsByState"];
    let counts = lists.iter().filter_map(|list| contexts[*list].as_array());
    let mut checks = Checks::default();
    for of in counts.flatten() {
        let count = of["count"].as_u64().unwrap_or(0) as usize;
        add(&mut checks, of["state"].as_str().unwrap_or(""), count);
    }
    checks
}

/// Whether a later run can have taken the place of one that did not pass.
fn is_doubtful(counted: &Checks) -> bool {
    counted.failed + counted.cancelled > 0
}

/// What can be said by the counts alone. Of one that was cancelled nobody knows then whether it
/// ran again.
fn without_doubtful(counted: &Checks) -> Checks {
    Checks {
        cancelled: 0,
        passed: match counted.cancelled > 0 && counted.failed == 0 {
            true => 0,
            false => counted.passed,
        },
        ..*counted
    }
}

/// Has the checks of those that are just counted by the last of each, or says only what the counts
/// can tell.
pub(super) fn ask_for_last_checks<'a>(
    gh: &Gh,
    of: &GithubRepository,
    counted: impl Iterator<Item = &'a mut PullRequest>,
) {
    let mut doubtful: Vec<_> =
        counted.filter(|of| is_doubtful(&of.checks)).collect();
    let mut is_reached = true;
    for some in doubtful.chunks_mut(IN_ONE) {
        let mut last = HashMap::new();
        if is_reached {
            let numbers: Vec<_> = some.iter().map(|of| of.number).collect();
            match gh.ask(&of.host, &of_last_checks(of, &numbers)) {
                Ok(answer) => last = answer_of_last_checks(&answer),
                Err(err) => {
                    tracing::error!("{err:?}");
                    is_reached = false;
                }
            }
        }
        for of in some {
            let known = last.remove(&of.number);
            of.checks = known.unwrap_or_else(|| without_doubtful(&of.checks));
        }
    }
}

/// The question for the checks themselves.
fn of_last_checks(of: &GithubRepository, numbers: &[u64]) -> Value {
    let mut variables = Map::new();
    variables.insert("owner".to_string(), json!(of.owner));
    variables.insert("name".to_string(), json!(of.name));
    let (mut types, mut fields) = (String::new(), String::new());
    for (n, number) in numbers.iter().enumerate() {
        types += &format!(", $h{n}: Int!");
        fields += &format!("h{n}: pullRequest(number: $h{n}) {{ ...LastChecks }} ");
        variables.insert(format!("h{n}"), json!(number));
    }
    let query = format!(
        "query($owner: String!, $name: String!{types}) {{ \
        repository(owner: $owner, name: $name) {{ {fields}}} }} {LAST_CHECKS}"
    );
    json!({ "query": query, "variables": variables })
}

/// By the number of the pull request, of those whose checks it gives all of.
fn answer_of_last_checks(answer: &Answer) -> HashMap<u64, Checks> {
    let all = answer.data["repository"].as_object();
    let all = all.into_iter().flat_map(|all| all.values());
    all.filter_map(|of| {
        let commit = &of["commits"]["nodes"][0]["commit"];
        let contexts = &commit["statusCheckRollup"]["contexts"];
        let nodes = contexts["nodes"].as_array()?;
        let is_whole = contexts["totalCount"].as_u64()? <= AT_MOST as u64;
        is_whole.then_some((of["number"].as_u64()?, last_of(nodes)?))
    })
    .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    database_id: Option<u64>,
    name: String,
    status: String,
    conclusion: Option<String>,
    started_at: Option<String>,
    check_suite: Suite,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Suite {
    id: String,
    app: Option<Id>,
    workflow_run: Option<WorkflowRun>,
}

#[derive(Deserialize)]
struct WorkflowRun {
    event: String,
    workflow: Id,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

impl Run {
    fn state(&self) -> &str {
        let conclusion = self.conclusion.as_deref();
        conclusion.unwrap_or(&self.status)
    }

    /// Who runs it, and upon what.
    fn workflow(&self) -> [Option<&str>; 3] {
        let Suite {
            app, workflow_run, ..
        } = &self.check_suite;
        let run = workflow_run.as_ref();
        [
            app.as_ref().map(|app| app.id.as_str()),
            run.map(|run| run.workflow.id.as_str()),
            run.map(|run| run.event.as_str()),
        ]
    }

    /// The later the greater. One that waits to begin is after all that have.
    fn time(&self) -> (bool, Option<&str>, Option<u64>) {
        let waits = self.started_at.is_none() && self.conclusion.is_none();
        (waits, self.started_at.as_deref(), self.database_id)
    }
}

/// The last of each name in its workflow counts. None if one cannot be read.
fn last_of(nodes: &[Value]) -> Option<Checks> {
    let mut checks = Checks::default();
    let mut runs = Vec::new();
    for node in nodes {
        // GitHub gives the last status of each name alone.
        match node["__typename"].as_str()? {
            "StatusContext" => add(&mut checks, node["state"].as_str()?, 1),
            _ => runs.push(Run::deserialize(node).ok()?),
        }
    }
    runs.sort_by(|a, b| b.time().cmp(&a.time()));
    let mut last_suites = HashMap::new();
    let mut last = HashMap::new();
    for run in &runs {
        last_suites
            .entry(run.workflow())
            .or_insert(&run.check_suite.id);
        last.entry((run.workflow(), &run.name)).or_insert(run);
    }
    for run in last.into_values() {
        // One of many that was cancelled early has a name that no later run repeats.
        let is_of_the_last = *last_suites[&run.workflow()] == run.check_suite.id;
        if is_of_the_last || run.state() != "CANCELLED" {
            add(&mut checks, run.state(), 1);
        }
    }
    Some(checks)
}

#[cfg(test)]
mod tests {
    use lapce_rpc::github::Checks;
    use serde_json::{Value, json};

    use super::{answer_of_last_checks, counted, last_of, without_doubtful};

    fn counts([failed, cancelled, running, passed]: [usize; 4]) -> Checks {
        Checks {
            failed,
            cancelled,
            running,
            passed,
        }
    }

    #[test]
    fn they_are_counted_by_what_became_of_them() {
        let of = |states: &[&str]| {
            let states = states.iter().map(|of| json!({"state": of, "count": 2}));
            states.collect::<Vec<_>>()
        };
        let contexts = json!({
            "checkRunCountsByState": of(&[
                "SUCCESS", "NEUTRAL", "SKIPPED", "FAILURE", "TIMED_OUT",
                "CANCELLED", "IN_PROGRESS", "QUEUED",
            ]),
            "statusContextCountsByState": of(&["SUCCESS", "ERROR", "PENDING"]),
        });
        let commit =
            json!({"commit": {"statusCheckRollup": {"contexts": contexts}}});
        assert_eq!(counted(&commit), counts([6, 2, 6, 8]));
    }

    #[test]
    fn of_the_counts_alone_one_that_was_cancelled_says_nothing() {
        let left = |of| without_doubtful(&counts(of));
        assert_eq!(left([0, 3, 0, 8]), counts([0, 0, 0, 0]));
        assert_eq!(left([0, 3, 1, 8]), counts([0, 0, 1, 0]));
        assert_eq!(left([1, 3, 1, 8]), counts([1, 0, 1, 8]));
        assert_eq!(left([1, 0, 1, 8]), counts([1, 0, 1, 8]));
    }

    /// "name state minute", in a run of the workflow "ci" that began in that minute.
    fn run(words: &str) -> Value {
        let mut words = words.split(' ');
        let (name, state) = (words.next().unwrap(), words.next().unwrap());
        let minute = words.next().unwrap();
        let is_done = !matches!(state, "QUEUED" | "IN_PROGRESS");
        json!({
            "__typename": "CheckRun",
            "databaseId": 1,
            "name": name,
            "status": if is_done { "COMPLETED" } else { state },
            "conclusion": is_done.then_some(state),
            "startedAt": format!("2026-12-29T23:{minute}:00Z"),
            "checkSuite": {
                "id": format!("suite-{minute}"),
                "app": {"id": "actions"},
                "workflowRun": {"event": "pull_request", "workflow": {"id": "ci"}},
            },
        })
    }

    #[track_caller]
    fn check(runs: &[Value], expected: [usize; 4]) {
        let mut runs = runs.to_vec();
        for _ in 0..2 {
            assert_eq!(last_of(&runs), Some(counts(expected)), "{runs:?}");
            runs.reverse();
        }
    }

    #[test]
    fn the_last_of_each_counts() {
        for before in ["CANCELLED", "FAILURE", "TIMED_OUT"] {
            let first = run(&format!("test {before} 10"));
            check(&[first.clone(), run("test SUCCESS 20")], [0, 0, 0, 1]);
            check(&[first, run("test IN_PROGRESS 20")], [0, 0, 1, 0]);
        }
        check(
            &[run("test SUCCESS 10"), run("test FAILURE 20")],
            [1, 0, 0, 0],
        );
        check(
            &[run("test SUCCESS 10"), run("test CANCELLED 20")],
            [0, 1, 0, 0],
        );
        check(
            &[run("lint FAILURE 10"), run("test SUCCESS 20")],
            [1, 0, 0, 1],
        );
    }

    #[test]
    fn one_name_in_two_workflows_is_two() {
        let mut other = run("test FAILURE 10");
        other["checkSuite"]["workflowRun"]["workflow"]["id"] = json!("other");
        check(&[other, run("test SUCCESS 20")], [1, 0, 0, 1]);
        let mut upon_another = run("test CANCELLED 10");
        upon_another["checkSuite"]["workflowRun"]["event"] = json!("push");
        check(&[upon_another, run("test SUCCESS 20")], [0, 1, 0, 1]);
        let mut of_an_app = run("test FAILURE 10");
        of_an_app["checkSuite"]["workflowRun"] = Value::Null;
        check(&[of_an_app, run("test SUCCESS 20")], [1, 0, 0, 1]);
    }

    #[test]
    fn one_that_was_cancelled_before_a_later_run_is_not_of_it() {
        let early = run("test-${{matrix}} CANCELLED 10");
        check(
            &[
                early.clone(),
                run("test-1 SUCCESS 20"),
                run("test-2 SUCCESS 20"),
            ],
            [0, 0, 0, 2],
        );
        let mut of_the_same = run("test-1 SUCCESS 20");
        of_the_same["checkSuite"]["id"] = early["checkSuite"]["id"].clone();
        check(&[early, of_the_same], [0, 1, 0, 1]);
    }

    #[test]
    fn one_that_waits_to_begin_is_the_last() {
        let mut waits = run("test QUEUED 10");
        waits["startedAt"] = Value::Null;
        check(&[waits, run("test FAILURE 20")], [0, 0, 1, 0]);
        let mut second = run("test SUCCESS 20");
        second["databaseId"] = json!(2);
        check(&[run("test FAILURE 20"), second], [0, 0, 0, 1]);
    }

    #[test]
    fn a_recorded_answer_is_read() {
        let recorded: Value =
            serde_json::from_str(include_str!("recorded/checks.json")).unwrap();
        let of = |answer: &Value| {
            let answer = serde_json::from_value(answer.clone()).unwrap();
            answer_of_last_checks(&answer)
        };
        let all = of(&recorded);
        assert_eq!(
            all.into_iter().collect::<Vec<_>>(),
            [(4304, counts([0, 0, 0, 8]))]
        );

        let contexts =
            "/data/repository/h0/commits/nodes/0/commit/statusCheckRollup/contexts";
        let with = |path: &str, value: Value| {
            let mut answer = recorded.clone();
            *answer.pointer_mut(&format!("{contexts}/{path}")).unwrap() = value;
            of(&answer)
        };
        assert!(with("totalCount", json!(101)).is_empty(), "not all of them");
        assert!(with("nodes/3/name", Value::Null).is_empty());
        let status = json!({
            "__typename": "StatusContext", "context": "deploy", "state": "PENDING",
        });
        assert_eq!(with("nodes/0", status)[&4304], counts([0, 0, 1, 7]));
        assert!(of(&json!({"data": {"repository": {"h0": null}}})).is_empty());
    }
}
