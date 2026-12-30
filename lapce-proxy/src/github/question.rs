//! What GitHub is asked, and what its answers say.

use chrono::DateTime;
use lapce_rpc::{
    github::{
        Checks, GithubError, GithubRepository, OpenPullRequests, PullRequest,
        PullRequestState, clean,
    },
    source_control::ChangedLines,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::{gh::Answer, remotes::number_of};

/// What GitHub tells at once. What it has to work out is in the other one, for those that are open.
const FIELDS: &str = "fragment Fields on PullRequest { \
    number url title state isDraft author { login } \
    headRefName headRefOid headRepository { nameWithOwner } \
    headRepositoryOwner { login } baseRefName baseRefOid isCrossRepository \
    updatedAt } ";

const WORKED_OUT: &str = "fragment WorkedOut on PullRequest { \
    additions deletions \
    commits(last: 1) { nodes { commit { statusCheckRollup { contexts(first: 1) { \
    checkRunCountsByState { state count } \
    statusContextCountsByState { state count } } } } } } } ";

/// The first question about a repository. Its lists are of what is open.
pub(super) fn about(of: &GithubRepository) -> Value {
    let query = format!(
        "query($owner: String!, $name: String!, \
        $own: String!, $asked: String!, $seen: String!) {{ \
        viewer {{ login }} \
        repository(owner: $owner, name: $name) {{ \
        defaultBranchRef {{ name }} parent {{ name owner {{ login }} }} \
        open: pullRequests(states: OPEN) {{ totalCount }} }} \
        own: search(query: $own, type: ISSUE, first: 50) {{ nodes {{ ...Fields ...WorkedOut }} }} \
        asked: search(query: $asked, type: ISSUE, first: 50) {{ nodes {{ ...Fields ...WorkedOut }} }} \
        seen: search(query: $seen, type: ISSUE, first: 50) {{ nodes {{ ...Fields ...WorkedOut }} }} \
        }} {FIELDS} {WORKED_OUT}"
    );
    let search = |by: &str| {
        let GithubRepository { owner, name, .. } = of;
        format!("repo:{owner}/{name} is:pr is:open {by}:@me sort:updated-desc")
    };
    json!({
        "query": query,
        "variables": {
            "owner": of.owner,
            "name": of.name,
            "own": search("author"),
            "asked": search("review-requested"),
            "seen": search("reviewed-by"),
        },
    })
}

/// The question for the pull requests of branches, or for what is to be worked out of some.
pub(super) fn of_heads(
    of: &GithubRepository,
    heads: &[String],
    is_worked_out: bool,
) -> Value {
    let (fields_of_one, fragments) = match is_worked_out {
        true => ("...Fields ...WorkedOut", format!("{FIELDS} {WORKED_OUT}")),
        false => ("...Fields", FIELDS.to_string()),
    };
    let mut variables = Map::new();
    variables.insert("owner".to_string(), json!(of.owner));
    variables.insert("name".to_string(), json!(of.name));
    let (mut types, mut fields) = (String::new(), String::new());
    for (n, head) in heads.iter().enumerate() {
        // The names go beside the question, as anything can be in them.
        let value = match number_of(head) {
            Some(number) => {
                types += &format!(", $h{n}: Int!");
                fields += &format!(
                    "h{n}: pullRequest(number: $h{n}) {{ {fields_of_one} }} "
                );
                json!(number)
            }
            None => {
                types += &format!(", $h{n}: String!");
                fields += &format!(
                    "h{n}: pullRequests(headRefName: $h{n}, first: 5, \
                    orderBy: {{field: UPDATED_AT, direction: DESC}}) \
                    {{ nodes {{ {fields_of_one} }} }} "
                );
                json!(head.strip_prefix("refs/heads/").unwrap_or(head))
            }
        };
        variables.insert(format!("h{n}"), value);
    }
    let query = format!(
        "query($owner: String!, $name: String!{types}) {{ \
        repository(owner: $owner, name: $name) {{ {fields}}} }} {fragments}"
    );
    json!({ "query": query, "variables": variables })
}

/// What GitHub says of a repository and of whom it is asked by.
#[derive(Debug)]
pub(super) struct About {
    pub login: String,
    /// None if one cannot see it.
    pub repository: Option<AboutRepository>,
    pub own: Vec<PullRequest>,
    pub asked: Vec<PullRequest>,
    pub seen: Vec<PullRequest>,
    /// What it says of a part that it does not give.
    pub error: Option<GithubError>,
}

#[derive(Debug)]
pub(super) struct AboutRepository {
    pub default_branch: Option<String>,
    pub parent: Option<GithubRepository>,
    pub open: usize,
}

/// How many of all that are open are asked for at once.
const OF_ALL: usize = 30;

/// The question for some of all that are open, those after `after`.
pub(super) fn open_ones(of: &GithubRepository, after: Option<&str>) -> Value {
    let query = format!(
        "query($owner: String!, $name: String!, $after: String) {{ \
        repository(owner: $owner, name: $name) {{ \
        open: pullRequests(states: OPEN, first: {OF_ALL}, after: $after, \
        orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ \
        nodes {{ ...Fields ...WorkedOut }} pageInfo {{ endCursor hasNextPage }} }} }} \
        }} {FIELDS} {WORKED_OUT}"
    );
    json!({
        "query": query,
        "variables": { "owner": of.owner, "name": of.name, "after": after },
    })
}

pub(super) fn answer_of_open_ones(
    host: &str,
    answer: Answer,
) -> Result<OpenPullRequests, GithubError> {
    #[derive(Deserialize)]
    struct Data {
        repository: Option<Repository>,
    }
    #[derive(Deserialize)]
    struct Repository {
        open: Page,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Page {
        nodes: Vec<Value>,
        page_info: PageInfo,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PageInfo {
        end_cursor: Option<String>,
        has_next_page: bool,
    }
    let error = error_of(&answer);
    let data = data_of::<Data>(answer.data);
    let Some(repository) = data.and_then(|data| data.repository) else {
        return Err(error.unwrap_or(GithubError::NotReached));
    };
    let Page { nodes, page_info } = repository.open;
    let nodes = nodes.into_iter();
    Ok(OpenPullRequests {
        pull_requests: nodes.filter_map(|node| pull_request(host, node)).collect(),
        next: page_info.end_cursor.filter(|_| page_info.has_next_page),
    })
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct Nodes {
    nodes: Vec<Value>,
}

impl About {
    pub(super) fn of(host: &str, answer: Answer) -> Result<Self, GithubError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Data {
            viewer: Option<Login>,
            repository: Option<Repository>,
            own: Option<Nodes>,
            asked: Option<Nodes>,
            seen: Option<Nodes>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Repository {
            default_branch_ref: Option<Name>,
            parent: Option<Parent>,
            open: Option<Total>,
        }
        #[derive(Deserialize)]
        struct Name {
            name: String,
        }
        #[derive(Deserialize)]
        struct Parent {
            name: String,
            owner: Login,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Total {
            total_count: usize,
        }
        let error = error_of(&answer);
        let data = data_of::<Data>(answer.data);
        let Some((data, viewer)) = data
            .and_then(|mut data| Some((data.viewer.take()?, data)))
            .map(|(viewer, data)| (data, viewer))
        else {
            return Err(error.unwrap_or(GithubError::NotReached));
        };
        let list = |of: Option<Nodes>| {
            let nodes = of.into_iter().flat_map(|of| of.nodes);
            nodes.filter_map(|node| pull_request(host, node)).collect()
        };
        Ok(Self {
            login: viewer.login,
            repository: data.repository.map(|of| AboutRepository {
                default_branch: of.default_branch_ref.map(|of| of.name),
                parent: of.parent.map(|parent| GithubRepository {
                    host: host.to_string(),
                    owner: parent.owner.login,
                    name: parent.name,
                }),
                open: of.open.map_or(0, |open| open.total_count),
            }),
            own: list(data.own),
            asked: list(data.asked),
            seen: list(data.seen),
            error,
        })
    }
}

/// The pull requests of each of the `heads` that there is an answer for, the latest first, and what
/// GitHub says of a part that it does not give.
pub(super) fn answer_of_heads(
    host: &str,
    heads: &[String],
    answer: Answer,
) -> (Vec<(String, Vec<PullRequest>)>, Option<GithubError>) {
    #[derive(Deserialize)]
    struct Data {
        repository: Option<Map<String, Value>>,
    }
    let error = error_of(&answer);
    // It says of a number that is none of a pull request that it does not find it.
    let is_none = |name: &str| {
        answer.errors.iter().any(|error| {
            error.kind.as_deref() == Some(NOT_FOUND)
                && error.path.last().and_then(Value::as_str) == Some(name)
        })
    };
    let mut none = vec![false; heads.len()];
    for (n, none) in none.iter_mut().enumerate() {
        *none = is_none(&format!("h{n}"));
    }
    let data = data_of::<Data>(answer.data);
    let mut by_name = data.and_then(|data| data.repository).unwrap_or_default();
    let mut all = Vec::new();
    for (n, head) in heads.iter().enumerate() {
        let nodes = match by_name.remove(&format!("h{n}")) {
            Some(Value::Object(mut of)) => match of.remove("nodes") {
                Some(Value::Array(nodes)) => nodes,
                _ => vec![Value::Object(of)],
            },
            _ if none[n] => Vec::new(),
            _ => continue,
        };
        let nodes = nodes.into_iter();
        let list = nodes.filter_map(|node| pull_request(host, node));
        all.push((head.clone(), list.collect()));
    }
    let error = error
        .or_else(|| (all.len() < heads.len()).then_some(GithubError::NotReached));
    (all, error)
}

const NOT_FOUND: &str = "NOT_FOUND";

fn data_of<T: DeserializeOwned>(data: Value) -> Option<T> {
    let data = serde_json::from_value::<Option<T>>(data);
    data.inspect_err(|err| tracing::error!("{err:?}")).ok()?
}

/// The first that is not of a number alone.
fn error_of(answer: &Answer) -> Option<GithubError> {
    let mut errors = answer.errors.iter();
    let error = errors.find(|error| {
        let is_of_one = error.path.len() == 2;
        error.kind.as_deref() != Some(NOT_FOUND) || !is_of_one
    })?;
    Some(GithubError::Other(clean(&error.message)))
}

/// None for what is not whole, or leads to another place than `host`.
fn pull_request(host: &str, node: Value) -> Option<PullRequest> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Node {
        number: u64,
        url: String,
        title: String,
        state: String,
        is_draft: bool,
        author: Option<Login>,
        head_ref_name: String,
        head_ref_oid: String,
        head_repository: Option<NameWithOwner>,
        head_repository_owner: Option<Login>,
        base_ref_name: String,
        base_ref_oid: String,
        is_cross_repository: bool,
        additions: Option<usize>,
        deletions: Option<usize>,
        updated_at: String,
        commits: Option<Nodes>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct NameWithOwner {
        name_with_owner: String,
    }
    let node = data_of::<Node>(node)?;
    if !node.url.starts_with(&format!("https://{host}/")) {
        return None;
    }
    let commits = node.commits.map_or(Vec::new(), |commits| commits.nodes);
    Some(PullRequest {
        number: node.number,
        url: node.url,
        title: clean(&node.title),
        state: match node.state.as_str() {
            "OPEN" => PullRequestState::Open,
            "MERGED" => PullRequestState::Merged,
            _ => PullRequestState::Closed,
        },
        is_draft: node.is_draft,
        author: node.author.map(|author| author.login),
        head: node.head_ref_name,
        head_commit: node.head_ref_oid,
        head_repository: node.head_repository.map(|of| of.name_with_owner),
        head_owner: node.head_repository_owner.map(|owner| owner.login),
        base: node.base_ref_name,
        base_commit: node.base_ref_oid,
        is_from_another: node.is_cross_repository,
        lines: node
            .additions
            .zip(node.deletions)
            .map(|(added, removed)| ChangedLines { added, removed }),
        updated: DateTime::parse_from_rfc3339(&node.updated_at)
            .ok()?
            .timestamp(),
        checks: match node.state.as_str() {
            "OPEN" => commits.last().map(checks_of).unwrap_or_default(),
            _ => Checks::default(),
        },
        asks_review: false,
        is_reviewed: false,
    })
}

/// As `gh pr checks` has them.
fn checks_of(commit: &Value) -> Checks {
    let contexts = &commit["commit"]["statusCheckRollup"]["contexts"];
    let lists = ["checkRunCountsByState", "statusContextCountsByState"];
    let counts = lists.iter().filter_map(|list| contexts[*list].as_array());
    let mut checks = Checks::default();
    for of in counts.flatten() {
        let count = of["count"].as_u64().unwrap_or(0) as usize;
        match of["state"].as_str().unwrap_or("") {
            "SUCCESS" | "NEUTRAL" | "SKIPPED" => checks.passed += count,
            "ERROR" | "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" => checks.failed += count,
            _ => checks.running += count,
        }
    }
    checks
}

#[cfg(test)]
mod tests {
    use lapce_rpc::github::{Checks, GithubError};
    use serde_json::{Value, json};

    use super::{About, answer_of_heads, answer_of_open_ones, pull_request};

    const HOST: &str = "github.com";

    fn node() -> Value {
        let about = include_str!("recorded/about.json");
        let about: Value = serde_json::from_str(about).unwrap();
        about["data"]["own"]["nodes"][0].clone()
    }

    #[test]
    fn what_strangers_write_is_shown_on_one_line_as_it_is_read() {
        let mut node = node();
        let bad = "a\u{1b}[31m b\r\n\tc \u{202e}d\u{2066}e\u{7} f";
        node["title"] = json!(bad);
        node["author"] = Value::Null;
        node["headRepository"] = Value::Null;
        node["headRepositoryOwner"] = Value::Null;
        node["commits"]["nodes"][0]["commit"]["statusCheckRollup"] = Value::Null;
        let found = pull_request(HOST, node.clone()).unwrap();
        assert_eq!(found.title, "a [31m b c de f");
        assert_eq!((found.author, found.head_owner), (None, None));
        assert_eq!(found.checks, Checks::default());
        node["title"] = json!("\u{5e9}".repeat(400));
        let title = pull_request(HOST, node.clone()).unwrap().title;
        assert_eq!(title.chars().count(), 301);
        for url in ["https://github.com.example/x", "javascript:x"] {
            node["url"] = json!(url);
            assert_eq!(pull_request(HOST, node.clone()), None);
        }
    }

    #[test]
    fn checks_are_counted_by_what_became_of_them() {
        let mut node = node();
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
        let commit = &mut node["commits"]["nodes"][0]["commit"];
        *commit = json!({"statusCheckRollup": {"contexts": contexts}});
        let counted = Checks {
            failed: 8,
            running: 6,
            passed: 8,
        };
        assert_eq!(pull_request(HOST, node).unwrap().checks, counted);
    }

    #[test]
    fn an_answer_can_be_good_in_part() {
        let words = "Resource protected by organization SAML enforcement.";
        let mut answer: Value =
            serde_json::from_str(include_str!("recorded/about.json")).unwrap();
        answer["errors"] = json!([{
            "type": "FORBIDDEN",
            "path": ["repository", "parent"],
            "message": words,
        }]);
        answer["data"]["seen"]["nodes"][0] = Value::Null;
        let of =
            |answer: Value| About::of(HOST, serde_json::from_value(answer).unwrap());
        let about = of(answer.clone()).unwrap();
        let said = Some(GithubError::Other(words.to_string()));
        assert_eq!(about.error, said);
        assert_eq!((about.own.len(), about.seen.len()), (2, 1));
        answer["data"] = Value::Null;
        assert_eq!(of(answer).err(), said);

        let page = |repository: Value| {
            let page = json!({
                "data": {"repository": repository},
                "errors": [{"path": ["repository", "open", "nodes", 1], "message": words}],
            });
            answer_of_open_ones(HOST, serde_json::from_value(page).unwrap())
        };
        let some = page(json!({"open": {
            "nodes": [node(), null],
            "pageInfo": {"endCursor": "x", "hasNextPage": true},
        }}));
        let some = some.unwrap();
        assert_eq!(some.pull_requests.len(), 1);
        assert_eq!(some.next.as_deref(), Some("x"));
        let last = page(json!({"open": {
            "nodes": [],
            "pageInfo": {"endCursor": "x", "hasNextPage": false},
        }}));
        assert_eq!(last.unwrap().next, None);
        assert_eq!(page(Value::Null).err(), said);

        let heads = ["refs/heads/a", "refs/heads/b"].map(str::to_string);
        let answer = json!({
            "data": {"repository": {"h0": {"nodes": [node()]}, "h1": null}},
            "errors": [{"path": ["repository", "h1"], "message": words}],
        });
        let answer = serde_json::from_value(answer).unwrap();
        let (found, error) = answer_of_heads(HOST, &heads, answer);
        let half = json!({"data": {"repository": {"h0": {"nodes": []}}}});
        let half = serde_json::from_value(half).unwrap();
        let (some, not_whole) = answer_of_heads(HOST, &heads, half);
        assert_eq!((some.len(), not_whole), (1, Some(GithubError::NotReached)));
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0.as_str(), found[0].1.len()), ("refs/heads/a", 1));
        assert_eq!(error, said);
    }
}
