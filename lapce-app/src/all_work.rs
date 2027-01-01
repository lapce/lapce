//! The work there is in the repository of a window tab: its branches and its worktrees.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use floem::{
    Timer,
    reactive::{
        Effect, RcRwSignal, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate,
        SignalWith,
    },
};
use floem_store::{Field, Store};
use lapce_rpc::{
    RpcError,
    github::{
        FromGithub, GithubError, GithubRepository, OfBranch, OpenPullRequests,
        PullRequest, PullRequestState,
    },
    proxy::{ProxyResponse, ProxyRpcHandler},
    source_control::{
        AllWork, ListedWork, ReadAt, ReviewBase, ReviewError, WorkContent, WorkId,
        WorkName,
    },
};

use crate::{
    box_in_the_list::TurnedBoxes,
    looking::InFront,
    review::kept_work::{
        Content, Dot, KeptOfRepository, KeptWork, PullRequestThen, Seen,
    },
    work_search::{Query, WorkSearch},
};

/// How often its clock goes on.
const TICK: Duration = Duration::from_secs(30);

/// How often GitHub is asked while checks run.
const WHILE_CHECKS_RUN: Duration = Duration::from_secs(60);

/// How long the others are not asked for anew only as the panel comes back. Each time asks for all
/// pages that are known, out of the questions an hour that a person has for all programs.
const OTHERS_STAY: Duration = Duration::from_secs(5 * 60);

/// How often it is seen to whether a window behind another app shows.
const LOOK_OUT: Duration = Duration::from_secs(5);

/// How long the text of a search stands before the missing ones are asked for.
const TYPED: Duration = Duration::from_millis(500);

/// How many pages of a repository are searched, with those that were there before.
const PAGES: usize = 10;

/// How the list is seen.
#[derive(Clone, Debug, PartialEq)]
pub enum Sight {
    Front,
    /// Perhaps, as the window is behind another app.
    Behind,
    No,
}

/// What a row stands for: work that the clone has, or a pull request without a branch here.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowId {
    Work(WorkId),
    PullRequest(PullRequestId),
}

/// A pull request by the repository that it is made to and its number.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PullRequestId {
    pub repository: GithubRepository,
    pub number: u64,
}

/// The pull request of a row.
#[derive(Clone, Debug, PartialEq)]
pub struct PullRequestOfRow {
    pub of: PullRequest,
    /// Whether it is by who is signed in there.
    pub is_own: bool,
    /// Whether its base is another branch than the default one.
    pub is_on_another: bool,
    /// How many commits of the branch it does not have, as far as that is known.
    pub not_pushed: Option<usize>,
    /// Its branch here, by its short name. It has a row of its own if it has commits.
    pub branch: Option<String>,
    /// Whether a worktree has that branch.
    pub is_checked_out: bool,
}

/// A piece of work, with what is known of it from each side.
#[derive(Clone, Debug, PartialEq, Store)]
pub struct WorkRow {
    #[store(key, rename = key)]
    pub id: RowId,
    /// What git has of it.
    pub git: Option<ListedWork>,
    pub pull_request: Option<PullRequestOfRow>,
    /// Whether this tab has git make a worktree of it now.
    pub makes_worktree: bool,
    /// Whether it is one of all that are open and nothing to who is signed in.
    pub is_others: bool,
    /// Whether it has changed since one looked at it.
    pub has_changed: bool,
    /// Whether all of its lines are reviewed.
    pub is_reviewed: bool,
}

/// The pull requests that are nothing to who is signed in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Others {
    pub count: usize,
    /// How many of them are in the rows.
    pub known: usize,
    /// None once all are in the rows.
    pub more: Option<More>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum More {
    ToAsk,
    Asked,
    Failed(GithubError),
}

/// How far the others are looked through for a search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Looked {
    /// Whether there is a page that is still to be asked for.
    pub is_to_ask: bool,
    pub is_asking: bool,
    pub failed: Option<GithubError>,
    /// Where GitHub has to search itself, as it has more pages.
    pub rest: Option<GithubRepository>,
}

impl WorkRow {
    /// By the later of its own last change and that of its pull request.
    pub fn changed(&self) -> Option<i64> {
        let of_git = self.git.as_ref().map(|git| git.changed);
        of_git.max(self.pull_request.as_ref().map(|pr| pr.of.updated))
    }

    /// Whether it is merged or closed, with nothing in it that came after.
    pub fn is_done(&self) -> bool {
        let is_merged = self.git.as_ref().is_some_and(|git| git.is_merged);
        let Some(pr) = &self.pull_request else {
            return is_merged;
        };
        let has_changes = self.git.as_ref().is_some_and(|git| git.has_changes);
        // A squash is known to GitHub alone.
        pr.of.state != PullRequestState::Open
            && (is_merged || !has_changes && pr.not_pushed.unwrap_or(0) == 0)
    }

    /// Has it say what is new since `kept`. That is not of what is merged.
    fn has_signs(
        &mut self,
        kept: Option<&KeptWork>,
        pull_request: &PullRequestThen,
        now: i64,
    ) {
        let Some(git) = self.git.as_ref().filter(|_| !self.is_done()) else {
            return;
        };
        let content = git.content.as_ref().map(Content::from);
        let looked = kept.and_then(|kept| kept.looked.as_ref());
        let reviewed = kept.and_then(|kept| kept.reviewed.as_ref());
        let is_old = looked.is_some_and(|looked| looked.is_after(git.read, now));
        let news = content.as_ref().filter(|_| !is_old);
        let dot = KeptWork::dot(looked, news, pull_request);
        self.has_changed = dot == Dot::Shown;
        self.is_reviewed = KeptWork::is_reviewed(reviewed, content.as_ref());
    }

    /// Whether it was read before one looked, who saw something else. Gives when that was read. What
    /// was there then can be back since.
    fn is_behind(&self, kept: Option<&KeptWork>, now: i64) -> Option<i64> {
        let git = self.git.as_ref().filter(|_| !self.is_done())?;
        let looked = kept?.looked.as_ref()?;
        let content = Content::from(git.content.as_ref()?);
        let is_another = looked.content.as_ref() != Some(&content);
        (is_another && looked.is_after(git.read, now)).then_some(looked.read_at)
    }

    pub fn is_closed(&self) -> bool {
        let state = self.pull_request.as_ref().map(|pr| pr.of.state);
        state == Some(PullRequestState::Closed)
    }
}

/// The list and what is searched for in it.
#[derive(Default, Store)]
struct Listed {
    rows: Vec<WorkRow>,
    search: WorkSearch,
}

/// What each side has told last.
#[derive(Default)]
struct Told {
    work: Vec<ListedWork>,
    /// Whether what is told of from now on has come since.
    is_all: bool,
    github: Vec<FromGithub>,
    /// Those of the branches that are here.
    of_branches: Vec<OfBranch>,
    makes_worktree: HashSet<RowId>,
    /// The branches that worktrees are made with for pull requests, till GitHub's side knows them.
    made_for: HashMap<String, PullRequestId>,
    /// What came of all that are open.
    open: Vec<OpenOnes>,
    /// Work that was read before one looked at something else, and is asked for anew once for that
    /// look, by when what was looked at was read.
    asked_anew: HashMap<WorkId, i64>,
    is_asking: bool,
    failed: Option<GithubError>,
}

struct OpenOnes {
    of: GithubRepository,
    pull_requests: Vec<PullRequest>,
    next: Next,
    /// How many answers they came with.
    pages: usize,
    /// Those that take the place of them once they are as many, or all there are.
    anew: Option<Vec<PullRequest>>,
}

impl OpenOnes {
    /// Those that are known stay till the ones that are asked for from here on have come.
    fn begin_anew(&mut self) {
        self.next = Next::First;
        self.pages = 0;
        self.anew = None;
    }

    /// Whether these are known from before, and asked for once more or about to be.
    fn is_of_before(&self) -> bool {
        self.next == Next::First || self.anew.is_some()
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Next {
    /// The first of them, also where some are there from before.
    First,
    After(String),
    None,
}

struct Rows {
    rows: Vec<WorkRow>,
    others: Others,
    /// What is asked for next.
    next: Option<Page>,
    /// As that, for a search.
    to_search: Option<Page>,
    looked: Looked,
}

/// Those of a repository after the ones that this names.
type Page = (GithubRepository, Option<String>);

impl Told {
    fn makes_worktree_of(&self, id: &RowId) -> bool {
        let of = match id {
            RowId::Work(WorkId::Branch(branch)) => self.made_for.get(branch),
            _ => None,
        };
        self.makes_worktree.contains(id)
            || of.is_some_and(|of| {
                self.makes_worktree
                    .contains(&RowId::PullRequest(of.clone()))
            })
    }

    /// While one is made it is still asked for by its branch.
    fn forget_known(&mut self) {
        let of_branches = &self.of_branches;
        let is_known =
            |branch: &str| of_branches.iter().any(|of| of.branch == branch);
        self.made_for.retain(|branch, id| {
            let id = RowId::PullRequest(id.clone());
            self.makes_worktree.contains(&id) || !is_known(branch)
        });
    }

    /// The pull requests of the branches with how many commits those do not have.
    fn ids_of_branches(&self) -> HashMap<&String, (PullRequestId, Option<usize>)> {
        let made = self.made_for.iter();
        let made = made.map(|(branch, id)| (branch, (id.clone(), Some(0))));
        let told = self.of_branches.iter().map(|of| {
            let id = PullRequestId {
                repository: of.repository.clone(),
                number: of.number,
            };
            (&of.branch, (id, of.not_pushed))
        });
        made.chain(told).collect()
    }

    /// The pull request that each branch has now.
    fn pull_requests_then(&self) -> impl Fn(&WorkId) -> PullRequestThen + use<> {
        let is_told = !self.github.is_empty()
            && self.github.iter().all(|from| from.answered.is_some());
        let one = |(branch, (id, _)): (&String, (PullRequestId, _))| {
            let GithubRepository { host, owner, name } = id.repository;
            let one = format!("{host}/{owner}/{name}#{}", id.number);
            (branch.clone(), one)
        };
        let ones: HashMap<_, _> =
            self.ids_of_branches().into_iter().map(one).collect();
        move |id| {
            let one = match id {
                WorkId::Branch(name) => ones.get(name).cloned(),
                WorkId::Worktree(_) => None,
            };
            match one {
                Some(one) => PullRequestThen::One(one),
                None if is_told => PullRequestThen::None,
                None => PullRequestThen::NotTold,
            }
        }
    }

    fn pull_requests(&self) -> HashMap<String, PullRequest> {
        let of = |(branch, (id, _)): (&String, (PullRequestId, _))| {
            let mut github = self.github.iter();
            let from = github.find(|from| from.repository == id.repository)?;
            let mut all = from.pull_requests.iter();
            let pr = all.find(|pr| pr.number == id.number);
            let pr = pr.or_else(|| Some(self.open_one(&id)?.1))?;
            Some((branch.clone(), pr.clone()))
        };
        self.ids_of_branches().into_iter().filter_map(of).collect()
    }

    /// One of those that are open alone. A worktree can be made of one of another person, which
    /// GitHub's side tells of there.
    fn open_one(&self, id: &PullRequestId) -> Option<(&FromGithub, &PullRequest)> {
        let is_its = |of: &GithubRepository| *of == id.repository;
        let from = self.github.iter().find(|of| is_its(&of.repository))?;
        let open = self.open.iter().find(|open| is_its(&open.of))?;
        let mut open = open.pull_requests.iter();
        Some((from, open.find(|of| of.number == id.number)?))
    }

    fn rows(&self) -> Rows {
        let all: HashMap<_, _> = self
            .github
            .iter()
            .flat_map(|from| from.pull_requests.iter().map(move |of| (from, of)))
            .map(|(from, of)| {
                let repository = from.repository.clone();
                let number = of.number;
                (PullRequestId { repository, number }, (from, of))
            })
            .collect();
        let find =
            |id: &PullRequestId| all.get(id).copied().or_else(|| self.open_one(id));
        let row_of = |from: &FromGithub, of: &PullRequest, not_pushed| {
            let default = from.default_branch.as_ref();
            PullRequestOfRow {
                of: of.clone(),
                is_own: of.author.is_some() && of.author == from.login,
                is_on_another: default.is_some_and(|default| *default != of.base),
                not_pushed,
                branch: None,
                is_checked_out: false,
            }
        };
        // Its branch can be here and without commits of its own: git does not list it then.
        let alone = |from: &FromGithub, of: &PullRequest, id: &PullRequestId| {
            let its = self
                .of_branches
                .iter()
                .find(|of| of.number == id.number && of.repository == id.repository);
            let mut pr = row_of(from, of, its.and_then(|of| of.not_pushed));
            pr.is_checked_out = its.is_some_and(|of| of.is_checked_out);
            pr.branch = its.map(|of| {
                let name = of.branch.strip_prefix("refs/heads/");
                name.unwrap_or(&of.branch).to_string()
            });
            pr
        };
        let of_row = |id: &PullRequestId, not_pushed| {
            let (from, of) = find(id)?;
            Some(row_of(from, of, not_pushed))
        };
        let of_branches = self.ids_of_branches();
        let mut has_a_branch = HashSet::new();
        let mut rows: Vec<_> = self
            .work
            .iter()
            .map(|work| {
                let id = RowId::Work(work.id.clone());
                let of_it = match &work.name {
                    WorkName::Branch(name) => of_branches.get(name),
                    WorkName::Commit(_) => None,
                };
                let pull_request =
                    of_it.and_then(|(id, not_pushed)| of_row(id, *not_pushed));
                has_a_branch.extend(of_it.map(|(id, _)| id));
                WorkRow {
                    git: Some(work.clone()),
                    pull_request,
                    makes_worktree: self.makes_worktree_of(&id),
                    id,
                    is_others: false,
                    has_changed: false,
                    is_reviewed: false,
                }
            })
            .collect();
        let others = all.keys().filter(|id| !has_a_branch.contains(id));
        rows.extend(others.filter_map(|id| {
            let (from, of) = all.get(id)?;
            let pr = alone(from, of, id);
            let is_wanted = pr.is_own || pr.of.asks_review || pr.of.is_reviewed;
            (is_wanted && pr.of.state == PullRequestState::Open).then(|| {
                let id = RowId::PullRequest(id.clone());
                WorkRow {
                    git: None,
                    pull_request: Some(pr),
                    makes_worktree: self.makes_worktree.contains(&id),
                    is_others: false,
                    has_changed: false,
                    is_reviewed: false,
                    id,
                }
            })
        }));
        let listed: HashSet<PullRequestId> = rows
            .iter()
            .filter_map(|row| match &row.id {
                RowId::PullRequest(id) => Some(id.clone()),
                RowId::Work(_) => None,
            })
            .chain(has_a_branch.into_iter().cloned())
            .filter(|id| {
                let of = find(id).map(|(_, of)| of.state);
                of == Some(PullRequestState::Open)
            })
            .collect();
        let mut others = Others::default();
        let (mut next, mut to_search) = (None, None);
        let mut rest: Vec<&FromGithub> = Vec::new();
        for from in &self.github {
            let repository = &from.repository;
            let is_its = |id: &&PullRequestId| id.repository == *repository;
            let count = from.open.unwrap_or(0);
            let count = count.saturating_sub(listed.iter().filter(is_its).count());
            let known = self.open.iter().find(|open| open.of == *repository);
            let mut had = HashSet::new();
            let its = known.map_or(&[][..], |known| &known.pull_requests).iter();
            let its = its.filter_map(|of| {
                let id = PullRequestId {
                    repository: repository.clone(),
                    number: of.number,
                };
                // One can come twice, as they are in the order of their last change.
                let is_new = !listed.contains(&id) && had.insert(of.number);
                is_new.then(|| {
                    let pull_request = Some(alone(from, of, &id));
                    let id = RowId::PullRequest(id);
                    WorkRow {
                        git: None,
                        pull_request,
                        makes_worktree: self.makes_worktree.contains(&id),
                        is_others: true,
                        has_changed: false,
                        is_reviewed: false,
                        id,
                    }
                })
            });
            let before = rows.len();
            rows.extend(its);
            let came = rows.len() - before;
            let after = match known.map_or(&Next::First, |known| &known.next) {
                Next::First => (count > 0).then_some(None),
                Next::After(after) => Some(Some(after.clone())),
                Next::None => None,
            };
            others.known += came;
            others.count += match after {
                Some(_) => count.max(came),
                None => came,
            };
            if let Some(after) = after {
                let page = (repository.clone(), after);
                // Each was looked at: they are asked for anew, and there are no others.
                let is_known_whole = known.is_some_and(OpenOnes::is_of_before)
                    && (1..=came).contains(&count);
                let has_pages = known.is_none_or(|known| known.pages < PAGES);
                match is_known_whole {
                    true => {}
                    false if has_pages => {
                        to_search.get_or_insert_with(|| page.clone());
                    }
                    false => rest.push(from),
                }
                next.get_or_insert(page);
            }
        }
        others.more = next.is_some().then(|| match &self.failed {
            _ if self.is_asking => More::Asked,
            Some(err) => More::Failed(err.clone()),
            None => More::ToAsk,
        });
        // Of two the one that the other is a fork of has what is asked for.
        let is_parent = |of: &&&FromGithub| {
            let mut all = self.github.iter();
            all.any(|from| from.parent.as_ref() == Some(&of.repository))
        };
        let rest = rest.iter().find(is_parent).or(rest.first());
        let is_missing = to_search.is_some() || rest.is_some();
        let looked = Looked {
            is_to_ask: to_search.is_some(),
            is_asking: self.is_asking,
            failed: self.failed.clone().filter(|_| is_missing),
            rest: rest.map(|of| of.repository.clone()),
        };
        Rows {
            rows,
            others,
            next,
            to_search,
            looked,
        }
    }

    /// Takes what came for `after`. Whether the next ones are to be asked for at once, as fewer have
    /// come anew than were known.
    fn take_open_ones(
        &mut self,
        of: GithubRepository,
        after: Option<String>,
        answer: Result<OpenPullRequests, GithubError>,
    ) -> bool {
        self.is_asking = false;
        let answer = match answer {
            Ok(answer) => answer,
            Err(err) => {
                self.failed = Some(err);
                let known = self.open.iter_mut().find(|open| open.of == of);
                if let Some(known) = known.filter(|known| known.is_of_before()) {
                    known.begin_anew();
                }
                return false;
            }
        };
        // A server that names the same page again would be asked without end.
        let next = answer.next.filter(|next| after.as_ref() != Some(next));
        let next = next.map_or(Next::None, Next::After);
        let mut all = self.open.iter_mut();
        let Some(known) = all.find(|open| open.of == of) else {
            self.open.push(OpenOnes {
                of,
                pull_requests: answer.pull_requests,
                next,
                pages: 1,
                anew: None,
            });
            return false;
        };
        known.next = next;
        known.pages += 1;
        let mut anew = match (known.anew.take(), after) {
            (_, None) => Vec::new(),
            (Some(anew), _) => anew,
            (None, _) => {
                known.pull_requests.extend(answer.pull_requests);
                return false;
            }
        };
        anew.extend(answer.pull_requests);
        // Else the rows after the first page would go, the one with the keys among them.
        let goes_on =
            known.next != Next::None && anew.len() < known.pull_requests.len();
        match goes_on {
            true => known.anew = Some(anew),
            false => known.pull_requests = anew,
        }
        goes_on
    }
}

#[derive(Clone)]
pub struct AllWorkData {
    /// The newest first. A row that is the same runs nothing when others change.
    pub rows: Field<Vec<WorkRow>>,
    /// The repository of all of it, or why there is none. None till it is told.
    pub repository: RwSignal<Option<Result<PathBuf, ReviewError>>>,
    /// The clock of the repository's machine, in seconds since 1970. It goes on by half minutes
    /// while the work is asked for.
    pub now: RwSignal<i64>,
    /// The repositories at GitHub, without their pull requests, some of which are in the rows.
    pub github: RwSignal<Vec<FromGithub>>,
    /// The pull requests of the branches that are here, by the full names of those. It is told with
    /// the panel closed too.
    pub of_branches: RwSignal<Rc<HashMap<String, PullRequest>>>,
    pub others: RwSignal<Others>,
    /// Whether they are listed. As long as they are, they are asked for with the rest.
    pub shows_others: RwSignal<bool>,
    pub looked: RwSignal<Looked>,
    pub search: Field<WorkSearch>,
    /// What starts GitHub's own command on the machine of the repository.
    pub gh: RwSignal<String>,
    /// What was looked at and reviewed of all of it.
    pub(crate) kept: RwSignal<Option<KeptOfRepository>>,
    /// The work in front of a person, in whichever window, which has no dot.
    pub(crate) in_front: RcRwSignal<Option<InFront>>,
    /// Why a key in the list did nothing, till the next one.
    pub note: RwSignal<Option<Cow<'static, str>>>,
    /// What a person did to the boxes in the list, the last at the end.
    pub(crate) turned: TurnedBoxes,
    told: Rc<RefCell<Told>>,
    tick: Rc<Cell<Option<Timer>>>,
    asks_again: Rc<Cell<Option<Timer>>>,
    /// Whether the list is asked for. It is told as it is now each time that begins.
    is_asked: Rc<Cell<bool>>,
    /// Runs from when the first of the others were asked for, unless that failed.
    others_stay: Rc<Cell<Option<Timer>>>,
    /// Whether the list is, for the pages that others are asked for by.
    is_in_sight: Rc<Cell<bool>>,
    /// Whether the window was covered, hidden or out on a side when that was last seen to.
    is_covered: RwSignal<bool>,
    /// The two timers that see to it: one for the next frame, and one for its absence.
    look_out: Rc<Cell<Option<[Timer; 2]>>>,
    /// Shows what came, once for all that comes in the same turn of the window.
    shows_soon: Rc<Cell<Option<Timer>>>,
    /// The clock of the repository's machine in milliseconds, as it was told and when.
    clock: Rc<Cell<(i64, Instant)>>,
    /// Whether some came that what is kept has not been told of.
    has_news: Rc<Cell<bool>>,
    cx: Scope,
    proxy: ProxyRpcHandler,
}

impl AllWorkData {
    /// With what is kept of the work.
    pub fn kept(mut self, kept: RwSignal<Option<KeptOfRepository>>) -> Self {
        self.kept = kept;
        self
    }

    /// With what all windows know to be in front of a person.
    pub fn in_front(mut self, in_front: RcRwSignal<Option<InFront>>) -> Self {
        self.in_front = in_front;
        self
    }

    pub fn new(cx: Scope, proxy: ProxyRpcHandler) -> Self {
        let (rows, search) = cx.enter(|| {
            let listed = Store::new(Listed::default());
            (listed.rows().to_field(), listed.search().to_field())
        });
        Self {
            rows,
            repository: cx.create_rw_signal(None),
            now: cx.create_rw_signal(0),
            github: cx.create_rw_signal(Vec::new()),
            of_branches: cx.create_rw_signal(Rc::default()),
            others: cx.create_rw_signal(Others::default()),
            shows_others: cx.create_rw_signal(false),
            looked: cx.create_rw_signal(Looked::default()),
            search,
            gh: cx.create_rw_signal("gh".to_string()),
            kept: cx.create_rw_signal(None),
            in_front: RcRwSignal::new(None),
            note: cx.create_rw_signal(None),
            turned: TurnedBoxes::default(),
            told: Rc::default(),
            tick: Rc::default(),
            asks_again: Rc::default(),
            is_asked: Rc::default(),
            others_stay: Rc::default(),
            is_in_sight: Rc::new(Cell::new(true)),
            is_covered: cx.create_rw_signal(false),
            look_out: Rc::default(),
            shows_soon: Rc::default(),
            clock: Rc::new(Cell::new((0, Instant::now()))),
            has_news: Rc::default(),
            cx,
            proxy,
        }
    }

    /// Asks with `bases` while the list is in sight, and no more while it is not.
    pub fn ask_while(
        &self,
        cx: Scope,
        sight: impl Fn() -> Sight + 'static,
        bases: impl Fn() -> Vec<(WorkId, ReviewBase)> + 'static,
    ) {
        let sight = cx.create_memo(move |_| sight());
        let is_covered = self.is_covered;
        let wanted = cx.create_memo(move |_| {
            let is_seen = match sight.get() {
                Sight::Front => true,
                Sight::Behind => !is_covered.get(),
                Sight::No => false,
            };
            is_seen.then(&bases)
        });
        let data = self.clone();
        cx.create_effect(move |was_asked: Option<bool>| {
            let bases = wanted.get();
            let is_asked = bases.is_some();
            match bases {
                Some(bases) => data.ask(bases),
                None if was_asked == Some(true) => data.ask_no_more(),
                None => {}
            }
            is_asked
        });
        // After the first question, which makes what is told of it.
        let data = self.clone();
        cx.create_effect(move |before: Option<Sight>| {
            let sight = sight.get();
            data.look_out_no_more();
            is_covered.set(false);
            if sight == Sight::Behind {
                data.proxy.look_seldom(true);
                data.look_out();
            } else if before == Some(Sight::Behind) {
                data.proxy.look_seldom(false);
            }
            sight
        });
    }

    /// Sees to it whether the window shows: one that does not has no frames.
    fn look_out(&self) {
        let has_frame = Rc::new(Cell::new(false));
        let (data, has_it) = (self.clone(), has_frame.clone());
        let frame = Timer::next_frame(move || {
            has_it.set(true);
            if data.is_covered.get_untracked() {
                data.is_covered.set(false);
                data.look_out();
            }
        });
        let data = self.clone();
        let rest = Timer::after(LOOK_OUT, move || match has_frame.get() {
            true => data.look_out(),
            // The frame that is still to come says that it shows again.
            false => data.is_covered.set(true),
        });
        self.look_out.set(Some([frame, rest]));
    }

    fn look_out_no_more(&self) {
        for timer in self.look_out.take().into_iter().flatten() {
            timer.cancel();
        }
    }

    /// Asks GitHub as `is_seen` begins to say so, and then once a minute while checks run.
    pub fn ask_github_while(&self, cx: Scope, is_seen: impl Fn() -> bool + 'static) {
        let is_seen = cx.create_memo(move |_| is_seen());
        let rows = self.rows;
        let has_running = cx.create_memo(move |_| {
            let runs = |row: &WorkRow| {
                // The answer has nothing of the others.
                let pr = row.pull_request.as_ref().filter(|_| !row.is_others);
                pr.is_some_and(|pr| pr.of.checks.running > 0)
            };
            rows.with(|rows| rows.iter().any(runs))
        });
        let data = self.clone();
        cx.create_effect(move |_| {
            if is_seen.get() {
                data.proxy.ask_github();
                if data.shows_others.get_untracked() && !data.others_are_new() {
                    data.ask_for_others_anew();
                }
            }
        });
        let data = self.clone();
        cx.create_effect(move |_| {
            if is_seen.get() && has_running.get() {
                data.ask_github_later();
            } else if let Some(timer) = data.asks_again.take() {
                timer.cancel();
            }
        });
    }

    /// Has the rows follow what is kept.
    pub(crate) fn follow_kept(&self, cx: Scope) {
        let kept = self.kept;
        let is_read = cx.create_memo(move |_| {
            kept.with(|kept| {
                kept.as_ref()?.all().with(Option::is_some).then_some(())
            })
        });
        let data = self.clone();
        cx.create_effect(move |_| {
            // Another repository has others.
            if kept.with(Option::is_some) && is_read.get().is_some() {
                data.are_there();
                data.take_news(true);
            }
        });
        let data = self.clone();
        let in_front = cx.create_memo(move |_| data.id_in_front());
        let data = self.clone();
        cx.create_effect(move |_| {
            in_front.track();
            kept.with(|kept| {
                if let Some(kept) = kept {
                    kept.all().track();
                }
            });
            data.show();
        });
    }

    /// The work of this repository that a person has in front.
    fn id_in_front(&self) -> Option<WorkId> {
        let kept = self.kept.get()?;
        self.in_front.with(|in_front| {
            let it = in_front.as_ref()?;
            let is_there = it.tab.strong_count() > 0 && it.kept.is_same(&kept);
            is_there.then(|| it.id.clone())
        })
    }

    /// Once some of them are told.
    fn are_there(&self) {
        let is_told = self
            .repository
            .with_untracked(|known| matches!(known, Some(Ok(_))));
        if let Some(kept) = self.kept.get_untracked().filter(|_| is_told) {
            let (works, is_all) = {
                let told = self.told.borrow();
                let works = told.work.iter().map(|work| work.id.clone());
                (works.collect::<Vec<_>>(), told.is_all)
            };
            // The rows are shown anew with it.
            kept.are_there(works, is_all);
        }
    }

    /// Takes over what needs no dot. `is_of_git` if the contents are news: those of before can be
    /// older than what another list has told.
    fn take_news(&self, is_of_git: bool) {
        let Some(kept) = self.kept.get_untracked() else {
            return;
        };
        let in_front = Effect::untrack(|| self.id_in_front());
        let now = self.at_most_now();
        let seen: Vec<_> = {
            let told = self.told.borrow();
            let then = told.pull_requests_then();
            kept.with_all(|known| {
                let seen = told.work.iter().filter_map(|work| {
                    let looked =
                        known.get(&work.id).and_then(|one| one.looked.as_ref());
                    let is_old =
                        looked.is_some_and(|looked| looked.is_after(work.read, now));
                    let content =
                        work.content.as_ref().filter(|_| is_of_git && !is_old);
                    let seen = Seen {
                        id: work.id.clone(),
                        content: content.map(Content::from),
                        read_at: work.read.began,
                        pull_request: then(&work.id),
                    };
                    let dot = KeptWork::dot(
                        looked,
                        seen.content.as_ref(),
                        &seen.pull_request,
                    );
                    let is_seen =
                        dot == Dot::TakenOver || in_front.as_ref() == Some(&work.id);
                    is_seen.then_some(seen)
                });
                seen.collect()
            })
        };
        kept.look(seen);
    }

    pub(crate) fn leave_note(&self) {
        if self.note.with_untracked(Option::is_some) {
            self.note.set(None);
        }
    }

    /// Somebody has looked at `id`, which had `content` then.
    pub(crate) fn look(&self, id: &WorkId, content: Option<(Content, ReadAt)>) {
        if let Some(kept) = self.kept.get_untracked() {
            kept.has_looked(id);
            let now = self.at_most_now();
            let content = content.filter(|(_, read)| {
                let looked = kept.looked(id);
                !looked.is_some_and(|looked| looked.is_after(*read, now))
            });
            kept.look([self.seen(id, content)]);
        }
    }

    /// `id` as the list has it, with this content.
    pub(crate) fn seen(
        &self,
        id: &WorkId,
        content: Option<(Content, ReadAt)>,
    ) -> Seen {
        let (content, read) = content.unzip();
        Seen {
            id: id.clone(),
            content,
            read_at: read.map_or(0, |read| read.began),
            pull_request: self.told.borrow().pull_requests_then()(id),
        }
    }

    /// The work here that has this pull request.
    pub(crate) fn work_with(&self, id: &PullRequestId) -> Option<WorkId> {
        let told = self.told.borrow();
        let of_branches = told.ids_of_branches();
        let has_it = |work: &&ListedWork| match &work.name {
            WorkName::Branch(name) => {
                of_branches.get(name).is_some_and(|(its, _)| its == id)
            }
            WorkName::Commit(_) => false,
        };
        Some(told.work.iter().find(has_it)?.id.clone())
    }

    pub(crate) fn is_told(&self, id: &WorkId) -> bool {
        self.told.borrow().work.iter().any(|work| work.id == *id)
    }

    /// Something else than the list has asked what `id` has now.
    pub(crate) fn receive_content(
        &self,
        id: &WorkId,
        content: WorkContent,
        read: ReadAt,
    ) {
        let is_newer = {
            let work = &mut self.told.borrow_mut().work;
            let work = work.iter_mut().find(|work| {
                work.id == *id
                    && work.read.ended <= read.ended
                    && work.content.as_ref() != Some(&content)
            });
            work.map(|work| {
                work.content = Some(content);
                work.read = read;
            })
            .is_some()
        };
        if is_newer {
            self.has_news.set(true);
            self.show();
            // The list has not heard of it, and tells nothing if it is gone again.
            if self.is_asked.get() {
                self.ask_anew(id);
            }
        }
    }

    pub(crate) fn host_to_sign_in_at(&self) -> String {
        self.github.with_untracked(|github| {
            let is_out =
                |of: &&FromGithub| of.error == Some(GithubError::NotSignedIn);
            let of = github.iter().find(is_out).or(github.first());
            of.map_or("github.com", |of| &of.repository.host)
                .to_string()
        })
    }

    fn ask_github_later(&self) {
        let data = self.clone();
        let timer = Timer::after(WHILE_CHECKS_RUN, move || {
            // The window tab can be closed by then.
            if data.github.try_with_untracked(|github| github.is_some()) {
                data.proxy.ask_github();
                data.ask_github_later();
            }
        });
        if let Some(before) = self.asks_again.replace(Some(timer)) {
            before.cancel();
        }
    }

    fn others_are_new(&self) -> bool {
        let timer = self.others_stay.take();
        self.others_stay.set(timer);
        timer.is_some()
    }

    fn others_stay_for(&self, how_long: Option<Duration>) {
        let timer = how_long.map(|how_long| {
            let others_stay = self.others_stay.clone();
            Timer::after(how_long, move || others_stay.set(None))
        });
        if let Some(before) = self.others_stay.replace(timer) {
            before.cancel();
        }
    }

    /// Asks for as many of the others as are known, from the first one. Those that are known stay
    /// till all of these have come.
    pub fn ask_for_others_anew(&self) {
        {
            let mut told = self.told.borrow_mut();
            if told.is_asking {
                return;
            }
            told.open.iter_mut().for_each(OpenOnes::begin_anew);
        }
        self.ask_for_others();
    }

    /// As a person says so. If GitHub did not answer, the rest can be of before too.
    pub fn try_for_others(&self) {
        self.try_for(|rows| rows.next);
    }

    /// Asks for the next page of those that a search looks through.
    fn ask_to_search(&self) {
        self.ask_for(|rows| rows.to_search);
    }

    /// As [`Self::try_for_others`], for a search.
    pub fn try_to_search(&self) {
        self.try_for(|rows| rows.to_search);
    }

    fn try_for(&self, which: fn(Rows) -> Option<Page>) {
        let has_failed =
            |others: &Others| matches!(others.more, Some(More::Failed(_)));
        if self.others.with_untracked(has_failed) {
            self.proxy.ask_github();
        }
        self.ask_for(which);
    }

    /// Asks for the missing ones while `is_seen` and a text is searched for, one page after another.
    /// Each letter begins the wait for the next one again.
    pub fn search_while(&self, cx: Scope, is_seen: impl Fn() -> bool + 'static) {
        let text = self.search.text();
        let query =
            cx.create_memo(move |_| text.with(|text| Query::from_text(text)));
        let is_typed = cx.create_rw_signal(false);
        cx.create_effect(move |before: Option<Option<Timer>>| {
            if let Some(timer) = before.flatten() {
                timer.cancel();
            }
            let is_there = query.with(Option::is_some);
            if is_typed.get_untracked() {
                is_typed.set(false);
            }
            is_there.then(|| {
                Timer::after(TYPED, move || {
                    is_typed.try_update(|is_typed| *is_typed = true);
                })
            })
        });
        let is_seen = cx.create_memo(move |_| is_seen());
        let is_in_sight = self.is_in_sight.clone();
        cx.create_effect(move |_| is_in_sight.set(is_seen.get()));
        let is_wanted = cx.create_memo(move |_| is_typed.get() && is_seen.get());
        let looked = self.looked;
        let goes_on = cx.create_memo(move |_| {
            let is_next =
                |of: &Looked| of.is_to_ask && !of.is_asking && of.failed.is_none();
            is_wanted.get() && looked.with(is_next)
        });
        let data = self.clone();
        cx.create_effect(move |was_wanted: Option<bool>| {
            let is_wanted = is_wanted.get();
            let goes_on = goes_on.get();
            let is_old =
                || !data.others_are_new() && !data.told.borrow().open.is_empty();
            if is_wanted && was_wanted != Some(true) && is_old() {
                data.ask_for_others_anew();
            } else if goes_on {
                data.ask_to_search();
            }
            is_wanted
        });
    }

    /// Asks for some more of the others, unless it does.
    pub fn ask_for_others(&self) {
        self.ask_for(|rows| rows.next);
    }

    fn ask_for(&self, which: fn(Rows) -> Option<Page>) {
        let (of, after) = {
            let mut told = self.told.borrow_mut();
            if told.is_asking {
                return;
            }
            let Some(next) = which(told.rows()) else {
                return;
            };
            told.is_asking = true;
            told.failed = None;
            next
        };
        if after.is_none() {
            self.others_stay_for(Some(OTHERS_STAY));
        }
        self.show();
        let data = self.clone();
        let asked = (of.clone(), after.clone());
        let send =
            self.cx
                .create_sender(move |answer: Result<ProxyResponse, RpcError>| {
                    let answer = match answer {
                        Ok(ProxyResponse::OpenPullRequests { answer }) => answer,
                        Ok(_) => return,
                        Err(err) => Err(GithubError::Other(err.message)),
                    };
                    let (of, after) = asked.clone();
                    data.receive_others(of, after, answer);
                });
        self.proxy.open_pull_requests(of, after, send);
    }

    fn receive_others(
        &self,
        of: GithubRepository,
        after: Option<String>,
        answer: Result<OpenPullRequests, GithubError>,
    ) {
        if answer.is_err() {
            self.others_stay_for(None);
        }
        let goes_on = {
            let mut told = self.told.borrow_mut();
            told.take_open_ones(of, after, answer)
        };
        if goes_on && self.others_are_wanted() {
            self.ask_for_others();
            return;
        }
        if goes_on {
            let mut told = self.told.borrow_mut();
            told.open.iter_mut().for_each(OpenOnes::begin_anew);
            self.others_stay_for(None);
        }
        self.show();
    }

    /// Whether somebody sees them, or would if they matched.
    fn others_are_wanted(&self) -> bool {
        let is_searched = || {
            let text = self.search.text();
            text.with_untracked(|text| Query::from_text(text).is_some())
        };
        let shows_others = self.shows_others.get_untracked();
        self.is_in_sight.get() && (shows_others || is_searched())
    }

    pub(crate) fn receive_from_github(
        &self,
        repositories: &[FromGithub],
        of_branches: &[OfBranch],
        program: &str,
    ) {
        if self.gh.with_untracked(|gh| gh != program) {
            self.gh.set(program.to_string());
        }
        {
            let mut told = self.told.borrow_mut();
            told.github = repositories.to_vec();
            told.of_branches = of_branches.to_vec();
            told.forget_known();
        }
        self.show();
        self.take_news(false);
        let without = |from: &FromGithub| FromGithub {
            pull_requests: Vec::new(),
            ..from.clone()
        };
        let github: Vec<_> = repositories.iter().map(without).collect();
        if self.github.with_untracked(|known| *known != github) {
            self.github.set(github);
        }
    }

    fn go_on(&self) {
        let data = self.clone();
        let tick = Timer::after(TICK, move || {
            data.now.update(|now| *now += TICK.as_secs() as i64);
            data.go_on();
        });
        if let Some(before) = self.tick.replace(Some(tick)) {
            before.cancel();
        }
    }

    /// Has it told, now and as it changes, with the bases that a person chose. Each look costs the
    /// machine of the repository something, so [`Self::ask_no_more`] while nobody sees it.
    pub fn ask(&self, bases: Vec<(WorkId, ReviewBase)>) {
        self.is_asked.set(true);
        self.proxy.list_work(Some(bases));
        self.go_on();
    }

    /// What is known stays.
    pub fn ask_no_more(&self) {
        self.is_asked.set(false);
        self.proxy.list_work(None);
        if let Some(tick) = self.tick.take() {
            tick.cancel();
        }
    }

    pub(crate) fn makes_worktree_of(&self, id: &RowId) -> bool {
        self.told.borrow().makes_worktree_of(id)
    }

    /// Git makes one of `branch` for a row. The branch of a pull request is told of before anybody has
    /// looked which one is its.
    pub(crate) fn begin_worktree(&self, id: &RowId, branch: &str) {
        {
            let told = &mut self.told.borrow_mut();
            told.makes_worktree.insert(id.clone());
            if let RowId::PullRequest(of) = id {
                told.made_for.insert(branch.to_string(), of.clone());
            }
        }
        self.show();
    }

    pub(crate) fn end_worktree(&self, id: &RowId, is_made: bool) {
        {
            let told = &mut self.told.borrow_mut();
            told.makes_worktree.remove(id);
            if let RowId::PullRequest(id) = id
                && !is_made
            {
                told.made_for.retain(|_, of| of != id);
            }
            told.forget_known();
        }
        self.show();
    }

    pub(crate) fn receive(&self, all: &Result<AllWork, ReviewError>, now: i64) {
        let (list, repository) = match all {
            Ok(all) => (&all.list[..], Ok(all.repository.clone())),
            Err(err) => (&[][..], Err(err.clone())),
        };
        self.set_clock(now);
        let is_new = self
            .repository
            .with_untracked(|known| *known != Some(repository.clone()));
        self.told.borrow_mut().is_all = all.as_ref().is_ok_and(|all| all.is_all);
        // Without it there are no rows.
        if is_new {
            self.repository.set(Some(repository));
        }
        self.put(list, |_| false);
        self.show();
    }

    fn set_clock(&self, now: i64) {
        self.now.set(now);
        self.clock.set((now * 1000, Instant::now()));
    }

    /// The clock of the repository's machine, in milliseconds. It is told in seconds and comes late.
    pub(crate) fn at_most_now(&self) -> i64 {
        const LATE: i64 = 5_000;
        let (told, at) = self.clock.get();
        told + at.elapsed().as_millis() as i64 + LATE
    }

    pub(crate) fn receive_changes(
        &self,
        changed: &[ListedWork],
        gone: &[WorkId],
        is_all: bool,
        now: i64,
    ) {
        self.told.borrow_mut().is_all = is_all;
        let gone: HashSet<_> = gone.iter().collect();
        self.set_clock(now);
        self.put(changed, |id| !gone.contains(id));
        let timer = self.shows_soon.take().unwrap_or_else(|| {
            let data = self.clone();
            Timer::after(Duration::ZERO, move || data.show_what_came())
        });
        self.shows_soon.set(Some(timer));
    }

    fn show_what_came(&self) {
        let has_any = self.shows_soon.take().is_some();
        // The window tab can have been closed since.
        if has_any && self.now.try_get_untracked().is_some() {
            self.show();
        }
    }

    /// Puts `list` onto what is there, of which the rest stays that `stays`.
    fn put(&self, list: &[ListedWork], stays: impl Fn(&WorkId) -> bool) {
        let mut new: HashMap<_, _> =
            list.iter().map(|work| (&work.id, work)).collect();
        self.told.borrow_mut().work.retain_mut(|work| {
            if let Some(newer) = new.remove(&work.id) {
                *work = newer.clone();
                return true;
            }
            stays(&work.id)
        });
        let new = list.iter().filter(|work| new.contains_key(&work.id));
        self.told.borrow_mut().work.extend(new.cloned());
        self.has_news.set(true);
    }

    fn put_signs(&self, rows: &mut [WorkRow]) {
        let Some(kept) = self.kept.get_untracked() else {
            return;
        };
        let in_front = Effect::untrack(|| self.id_in_front());
        let then = self.told.borrow().pull_requests_then();
        let now = self.at_most_now();
        let mut behind = HashMap::new();
        kept.with_all(|known| {
            for row in rows {
                let Some(id) = row.git.as_ref().map(|git| git.id.clone()) else {
                    continue;
                };
                let one = known.get(&id).copied();
                row.has_signs(one, &then(&id), now);
                if in_front.as_ref() == Some(&id) {
                    row.has_changed = false;
                } else if let Some(read_at) = row.is_behind(one, now) {
                    behind.insert(id, read_at);
                }
            }
        });
        if !self.is_asked.get() {
            return;
        }
        let asked = &mut self.told.borrow_mut().asked_anew;
        for (id, read_at) in &behind {
            if asked.get(id) != Some(read_at) {
                self.ask_anew(id);
            }
        }
        *asked = behind;
    }

    /// Has the list tell the row of `id` once more as it is now, also if that is as it was.
    fn ask_anew(&self, id: &WorkId) {
        self.proxy.work_files(id.clone(), false, |_| {});
    }

    fn show(&self) {
        if let Some(timer) = self.shows_soon.take() {
            timer.cancel();
        }
        let of_branches = self.told.borrow().pull_requests();
        if self
            .of_branches
            .with_untracked(|known| **known != of_branches)
        {
            self.of_branches.set(Rc::new(of_branches));
        }
        // A pull request would stand alone till its branch is told of.
        let is_told = |known: &Option<Result<_, _>>| matches!(known, Some(Ok(_)));
        let (mut rows, others, looked) =
            match self.repository.with_untracked(is_told) {
                true => {
                    let now = self.told.borrow().rows();
                    (now.rows, now.others, now.looked)
                }
                false => Default::default(),
            };
        self.put_signs(&mut rows);
        // Those of one time keep the places that they had.
        let places: HashMap<_, _> = self.rows.with_untracked(|rows| {
            rows.iter()
                .enumerate()
                .map(|(at, row)| (row.id.clone(), at))
                .collect()
        });
        rows.sort_by_cached_key(|row| {
            let place = places.get(&row.id).copied().unwrap_or(usize::MAX);
            let number = match &row.id {
                RowId::Work(_) => 0,
                RowId::PullRequest(id) => id.number,
            };
            (Reverse(row.changed()), place, Reverse(number))
        });
        self.rows.patch(rows);
        if self.others.with_untracked(|known| *known != others) {
            self.others.set(others);
        }
        if self.looked.with_untracked(|known| *known != looked) {
            self.looked.set(looked);
        }
        if self.has_news.take() {
            self.are_there();
            self.take_news(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        path::Path,
        rc::Rc,
    };

    use floem::{
        headless::{HeadlessHarness, TestRoot},
        reactive::{Effect, Scope, SignalGet, SignalUpdate},
        views::Empty,
    };
    use lapce_rpc::{
        github::{
            Checks, FromGithub, GithubError, GithubRepository, OfBranch,
            OpenPullRequests, PullRequest, PullRequestState,
        },
        proxy::{ProxyNotification, ProxyRequest, ProxyRpc, ProxyRpcHandler},
        source_control::{
            AllWork, ChangedLines, ListedWork, ReadAt, ReviewBase, ReviewError,
            StandsOn, WorkContent, WorkId, WorkName,
        },
    };

    use crate::work_search;

    use super::{
        AllWorkData, Looked, More, PullRequestId, PullRequestOfRow, RowId, Sight,
        WorkRow,
    };
    use crate::{
        looking::InFront,
        review::kept_work::{AllKeptWork, KeptOfRepository},
    };

    fn pull_request(number: u64, author: &str) -> PullRequest {
        PullRequest {
            number,
            url: String::new(),
            title: format!("Title {number}"),
            state: PullRequestState::Open,
            is_draft: false,
            author: Some(author.to_string()),
            head: "head".to_string(),
            head_commit: String::new(),
            head_repository: None,
            head_owner: None,
            base: "main".to_string(),
            base_commit: String::new(),
            is_from_another: false,
            lines: None,
            updated: 0,
            checks: Checks::default(),
            asks_review: false,
            is_reviewed: false,
        }
    }

    fn told(pull_requests: Vec<PullRequest>) -> FromGithub {
        FromGithub {
            repository: GithubRepository {
                host: "github.com".to_string(),
                owner: "lapce".to_string(),
                name: "lapce".to_string(),
            },
            remotes: vec!["origin".to_string()],
            parent: None,
            login: Some("me".to_string()),
            default_branch: Some("main".to_string()),
            open: Some(80),
            pull_requests,
            answered: None,
            error: None,
        }
    }

    fn of_branch(n: i64, number: u64) -> OfBranch {
        OfBranch {
            branch: format!("refs/heads/b{n}"),
            is_checked_out: number == 1,
            repository: told(Vec::new()).repository,
            number,
            not_pushed: Some(0),
        }
    }

    /// With what the window does at the end of its turn.
    fn receives(
        data: &AllWorkData,
        changed: &[ListedWork],
        gone: &[WorkId],
        now: i64,
    ) {
        data.receive_changes(changed, gone, true, now);
        data.show_what_came();
    }

    /// Each as "b1 #2", or "#2" for a pull request alone.
    fn shown(data: &AllWorkData) -> Vec<String> {
        let row = |row: WorkRow| {
            let git = row.git.map(|git| git.short);
            let pr = row.pull_request.map(|pr| format!("#{}", pr.of.number));
            [git, pr]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        };
        data.rows.get_untracked().into_iter().map(row).collect()
    }

    #[test]
    fn a_pull_request_is_in_the_row_of_its_branch_or_in_its_own() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        let mut asked = pull_request(3, "ann");
        asked.asks_review = true;
        asked.updated = 995;
        let mut reviewed = pull_request(4, "ann");
        reviewed.is_reviewed = true;
        reviewed.updated = 985;
        let mut closed = pull_request(6, "me");
        closed.state = PullRequestState::Closed;
        let mut later = pull_request(2, "ann");
        later.updated = 2_000;
        let all = vec![
            pull_request(1, "me"),
            later,
            asked,
            reviewed,
            // It is known by the name of its branch alone.
            pull_request(5, "ann"),
            closed,
            pull_request(7, "me"),
        ];
        let of_branches = [of_branch(1, 1), of_branch(3, 2), of_branch(4, 2)];
        data.receive_from_github(&[told(all.clone())], &of_branches, "gh");
        assert!(shown(&data).is_empty(), "till the branches are told");
        data.receive(&self::all((0..5).map(work).collect()), 1);
        // 2 has changed later than its two branches.
        let expected = ["b3 #2", "b4 #2", "b0", "#3", "b1 #1", "#4", "b2", "#7"];
        assert_eq!(shown(&data), expected);
        let row = |id: RowId| data.rows.by_key(id).get_untracked();
        let of = |n: i64| row(RowId::Work(work(n).id)).pull_request.unwrap();
        assert!(of(1).is_own && !of(3).is_own);

        // Its branch has no commits of its own any more, then no branch is its, and then the
        // repository has gone.
        let alone = |number| {
            let repository = told(Vec::new()).repository;
            let row = row(RowId::PullRequest(PullRequestId { repository, number }));
            let pr = row.pull_request.unwrap();
            assert_eq!(pr.is_checked_out, pr.branch.is_some());
            pr.branch
        };
        receives(&data, &[], &[work(1).id], 2);
        assert_eq!(alone(1).as_deref(), Some("b1"));
        assert_eq!(alone(7), None);
        data.receive_from_github(&[told(all.clone())], &of_branches[1..], "gh");
        assert_eq!(alone(1), None);
        data.receive_from_github(&[], &[], "gh");
        assert_eq!(shown(&data), ["b0", "b2", "b3", "b4"]);
        data.receive_from_github(&[told(all)], &of_branches, "gh");
        data.receive(&Err(ReviewError::NoRepository), 3);
        assert!(shown(&data).is_empty());
        cx.dispose();
    }

    /// The one that was forked has what GitHub is asked to search.
    #[test]
    fn a_search_looks_through_ten_pages_of_each_repository() {
        let cx = Scope::new();
        let proxy = ProxyRpcHandler::new();
        let data = AllWorkData::new(cx, proxy.clone());
        let mut fork = told(Vec::new());
        let mut forked = told(Vec::new());
        forked.repository.owner = "upstream".to_string();
        fork.parent = Some(forked.repository.clone());
        data.receive(&all(vec![work(1)]), 1);
        data.receive_from_github(&[fork.clone(), forked.clone()], &[], "gh");
        let looked = || data.looked.get_untracked();
        let answers = |of: &FromGithub, page: u64| {
            let before = page.checked_sub(1).map(|page| format!("p{page}"));
            let mut one = pull_request(page + 1, "ann");
            one.url = format!("{}/{page}", of.repository.owner);
            let answer = OpenPullRequests {
                pull_requests: vec![one],
                next: Some(format!("p{page}")),
            };
            data.receive_others(of.repository.clone(), before, Ok(answer));
        };
        // Three were there before.
        for page in 0..3 {
            data.ask_for_others();
            answers(&fork, page);
        }
        for (of, pages) in [(&fork, 3..10), (&forked, 0..10_u64)] {
            for page in pages {
                assert!(looked().is_to_ask);
                if page == 5 {
                    let before = Some("p4".to_string());
                    let failed = Err(GithubError::NotReached);
                    data.ask_to_search();
                    data.receive_others(of.repository.clone(), before, failed);
                    assert!(looked().failed.is_some());
                    // For the search, where scrolling would go on in the first one.
                    data.try_to_search();
                } else {
                    data.ask_to_search();
                }
                let asked = proxy.rx().try_iter().filter_map(|rpc| match rpc {
                    ProxyRpc::Request(
                        _,
                        ProxyRequest::OpenPullRequests { repository, after },
                    ) => Some((repository, after)),
                    _ => None,
                });
                let after = page.checked_sub(1).map(|page| format!("p{page}"));
                let asked = asked.last();
                assert_eq!(asked, Some((of.repository.clone(), after)));
                assert!(looked().is_asking);
                answers(of, page);
            }
        }
        let at_end = Looked {
            rest: Some(forked.repository.clone()),
            ..Looked::default()
        };
        assert_eq!(looked(), at_end);
        data.ask_to_search();
        assert_eq!(proxy.rx().try_iter().count(), 0);
        assert_eq!(data.others.get_untracked().known, 20);
        data.ask_for_others();
        assert_eq!(proxy.rx().try_iter().count(), 1, "one can go on scrolling");

        // Anew they are looked through as far as before, and once more if that failed.
        let failed = || Err(GithubError::NotReached);
        let next = Some("p9".to_string());
        data.receive_others(fork.repository.clone(), next, failed());
        work_search::write(data.search, "title".to_string());
        for has_failed in [false, true] {
            data.ask_for_others_anew();
            assert!(looked().is_to_ask, "after a failure: {has_failed}");
            answers(&fork, 0);
            answers(&fork, 1);
            let before = Some("p1".to_string());
            data.receive_others(fork.repository.clone(), before, failed());
            assert!(looked().is_to_ask && looked().failed.is_some());
            proxy.rx().try_iter().count();
            data.try_to_search();
            let is_first = |rpc| {
                let ProxyRpc::Request(_, request) = rpc else {
                    return false;
                };
                matches!(request, ProxyRequest::OpenPullRequests { after: None, .. })
            };
            assert!(proxy.rx().try_iter().any(is_first));
            data.receive_others(fork.repository.clone(), None, failed());
        }
        data.ask_to_search();
        for page in 0..10 {
            assert!(data.looked.get_untracked().is_asking, "at {page}");
            answers(&fork, page);
        }
    }

    /// Known all, and then asked for anew.
    #[test]
    fn what_is_known_was_looked_at_till_it_has_come_anew() {
        let cx = Scope::new();
        let proxy = ProxyRpcHandler::new();
        let data = AllWorkData::new(cx, proxy.clone());
        let mut from = told(Vec::new());
        from.open = Some(3);
        let of = from.repository.clone();
        data.receive(&all(vec![work(1)]), 1);
        data.receive_from_github(&[from], &[], "gh");
        let asked = || {
            let asked = proxy.rx().try_iter().filter_map(|rpc| match rpc {
                ProxyRpc::Request(
                    _,
                    ProxyRequest::OpenPullRequests { after, .. },
                ) => Some(after),
                _ => None,
            });
            asked.collect::<Vec<_>>()
        };
        let comes = |after: Option<&str>, numbers: &[u64], next: Option<&str>| {
            let pull_requests = numbers.iter().map(|n| pull_request(*n, "ann"));
            let answer = OpenPullRequests {
                pull_requests: pull_requests.collect(),
                next: next.map(str::to_string),
            };
            data.receive_others(of.clone(), after.map(str::to_string), Ok(answer));
        };
        let is_seen = cx.create_rw_signal(true);
        data.search_while(cx, move || is_seen.get());
        work_search::write(data.search, "zig".to_string());
        data.ask_for_others();
        comes(None, &[11, 12], Some("a"));
        assert!(data.looked.get_untracked().is_to_ask);
        data.ask_to_search();
        comes(Some("a"), &[13], None);
        assert_eq!(data.looked.get_untracked(), Looked::default());
        asked();

        data.ask_for_others_anew();
        let looked = || data.looked.get_untracked();
        assert!(!looked().is_to_ask && looked().failed.is_none());
        let failed = Err(GithubError::NotReached);
        data.receive_others(of.clone(), None, failed);
        assert!(!looked().is_to_ask && looked().failed.is_none());

        // Each page only while somebody waits for it.
        asked();
        data.ask_for_others_anew();
        comes(None, &[11, 12], Some("a"));
        assert_eq!(asked(), [None, Some("a".to_string())]);
        comes(Some("a"), &[13], None);
        let empties = || {
            work_search::write(data.search, String::new());
        };
        for (what, leaves) in [
            ("the field", &empties as &dyn Fn()),
            ("the panel", &|| is_seen.set(false)),
        ] {
            work_search::write(data.search, "zig".to_string());
            data.ask_for_others_anew();
            leaves();
            comes(None, &[11, 12], Some("a"));
            assert_eq!(asked(), [None], "{what}");
            assert_eq!(data.others.get_untracked().known, 3, "they stay");
            assert!(!data.others_are_new(), "they are asked for again");
        }
        cx.dispose();
    }

    /// The two count for themselves.
    #[test]
    fn a_branch_has_the_pull_request_of_its_own_repository() {
        let data = AllWorkData::new(Scope::new(), ProxyRpcHandler::new());
        let titled = |title: &str| {
            let mut pull_request = pull_request(1, "me");
            pull_request.title = title.to_string();
            told(vec![pull_request])
        };
        let fork = titled("of the fork");
        let mut forked = titled("of the one that was forked");
        forked.repository.owner = "upstream".to_string();
        let mut branches = [of_branch(1, 1), of_branch(2, 1)];
        branches[1].repository = forked.repository.clone();
        data.receive_from_github(&[fork, forked], &branches, "gh");
        let of = data.of_branches.get_untracked();
        let title = |name: &str| of[&format!("refs/heads/{name}")].title.clone();
        assert_eq!(title("b1"), "of the fork");
        assert_eq!(title("b2"), "of the one that was forked");
    }

    /// GitHub's side tells of it with those that are open alone.
    #[test]
    fn a_branch_has_the_pull_request_of_another_person() {
        let data = AllWorkData::new(Scope::new(), ProxyRpcHandler::new());
        let github = told(Vec::new());
        let repository = github.repository.clone();
        data.receive_from_github(&[github], &[of_branch(2, 3)], "gh");
        let number = || {
            let of = data.of_branches.get_untracked();
            of.get("refs/heads/b2").map(|of| of.number)
        };
        assert_eq!(number(), None);
        let answer = OpenPullRequests {
            pull_requests: vec![pull_request(4, "ann"), pull_request(3, "ann")],
            next: None,
        };
        data.receive_others(repository, None, Ok(answer));
        assert_eq!(number(), Some(3));
    }

    #[test]
    fn those_of_others_come_in_pages() {
        let cx = Scope::new();
        let proxy = ProxyRpcHandler::new();
        let data = AllWorkData::new(cx, proxy.clone());
        // Two of 80 are in the list, and one that is closed.
        let mut closed = pull_request(6, "me");
        closed.state = PullRequestState::Closed;
        let own = told(vec![pull_request(1, "me"), pull_request(2, "me"), closed]);
        let of_branches = [of_branch(1, 1), of_branch(2, 6)];
        data.receive(&all(vec![work(1), work(2)]), 1);
        data.receive_from_github(&[own.clone()], &of_branches, "gh");
        let others = || {
            let others = data.others.get_untracked();
            (others.count, others.more)
        };
        assert_eq!(others(), (78, Some(More::ToAsk)));
        let asked = || {
            let of = proxy.rx().try_iter().filter_map(|rpc| match rpc {
                ProxyRpc::Request(
                    _,
                    ProxyRequest::OpenPullRequests { repository, after },
                ) => Some((repository.name, after)),
                _ => None,
            });
            of.collect::<Vec<_>>()
        };
        let comes = |after: Option<&str>, answer: Result<(&[u64], _), _>| {
            let answer = answer.map(|(numbers, next): (_, Option<&str>)| {
                let of = |number: &u64| pull_request(*number, "ann");
                OpenPullRequests {
                    pull_requests: numbers.iter().map(of).collect(),
                    next: next.map(str::to_string),
                }
            });
            let after = after.map(str::to_string);
            let of = own.repository.clone();
            data.receive_others(of, after, answer);
        };
        let others_of_rows = || {
            let rows = data.rows.get_untracked().into_iter();
            let others = rows.filter(|row| row.is_others);
            let numbers = others.map(|row| row.pull_request.unwrap().of.number);
            numbers.collect::<Vec<_>>()
        };
        data.ask_for_others_anew();
        data.ask_for_others();
        let lapce = |after: Option<&str>| {
            vec![("lapce".to_string(), after.map(str::to_string))]
        };
        assert_eq!(asked(), lapce(None), "one question at a time");
        assert_eq!(others(), (78, Some(More::Asked)));
        comes(None, Ok((&[80, 2, 79], Some("a"))));
        assert!(data.others_are_new());
        assert_eq!(others_of_rows(), [80, 79], "2 is in the list");
        assert_eq!(others(), (78, Some(More::ToAsk)));

        data.ask_for_others();
        assert_eq!(asked(), lapce(Some("a")));
        comes(Some("a"), Err(GithubError::NotReached));
        let failed = Some(More::Failed(GithubError::NotReached));
        assert_eq!(others(), (78, failed));
        assert!(
            !data.others_are_new(),
            "it is tried again as one comes back"
        );
        assert_eq!(others_of_rows(), [80, 79]);
        data.ask_for_others();
        assert_eq!(asked(), lapce(Some("a")));
        assert_eq!(others(), (78, Some(More::Asked)));
        // One that has changed meanwhile moved to an earlier page, and pushed another down.
        comes(Some("a"), Ok((&[79, 78], None)));
        assert_eq!(others_of_rows(), [80, 79, 78]);
        assert_eq!(others(), (3, None), "no more, whatever was counted before");
        data.ask_for_others();
        assert!(asked().is_empty());

        // What is known stays till the first page is there again.
        data.shows_others.set(true);
        data.ask_for_others_anew();
        assert_eq!(asked(), lapce(None));
        assert_eq!(others_of_rows(), [80, 79, 78]);
        comes(None, Ok((&[81, 80], Some("b"))));
        assert_eq!(others_of_rows(), [80, 79, 78], "till as many are there");
        assert_eq!(asked(), lapce(Some("b")));
        // A page that has none of them is not the last one.
        comes(Some("b"), Ok((&[2], Some("c"))));
        assert_eq!(asked(), lapce(Some("c")));
        assert_eq!(others(), (78, Some(More::Asked)));
        // One that names itself as the next would be asked for without end.
        comes(Some("c"), Ok((&[], Some("c"))));
        assert_eq!(others(), (2, None));
        assert_eq!(others_of_rows(), [80, 81], "each where it was");

        // If one page fails, those that were known stay.
        data.ask_for_others_anew();
        assert_eq!(asked(), lapce(None));
        comes(None, Ok((&[82], Some("a"))));
        assert_eq!(asked(), lapce(Some("a")));
        comes(Some("a"), Err(GithubError::NotReached));
        assert_eq!(others_of_rows(), [80, 81]);
        data.ask_for_others();
        assert_eq!(asked(), lapce(None), "from the first");
        comes(None, Ok((&[82], Some("a"))));
        assert_eq!(asked(), lapce(Some("a")));
        comes(Some("a"), Ok((&[81, 77], Some("b"))));
        assert!(asked().is_empty(), "the others as they are scrolled to");
        assert_eq!(others_of_rows(), [81, 82, 77], "80 is merged");
        assert_eq!(others(), (78, Some(More::ToAsk)));
        data.receive_from_github(&[], &[], "gh");
        assert_eq!(others(), (0, None));
        assert!(others_of_rows().is_empty());
        cx.dispose();
    }

    #[test]
    fn rows_of_one_time_keep_their_places() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(2), work(1)]), 1);
        assert_eq!(shown(&data), ["b1", "b2"]);
        let mut later = work(2);
        later.changed = work(1).changed;
        receives(&data, &[later], &[], 2);
        assert_eq!(shown(&data), ["b1", "b2"]);
        cx.dispose();
    }

    #[test]
    fn what_is_merged_or_closed_is_done_unless_something_came_after() {
        let row = |state, is_merged, has_changes, not_pushed| {
            let mut git = work(1);
            (git.is_merged, git.has_changes) = (is_merged, has_changes);
            let mut of = pull_request(1, "me");
            let pull_request = |state| {
                of.state = state;
                PullRequestOfRow {
                    of,
                    is_own: true,
                    is_on_another: false,
                    not_pushed,
                    branch: None,
                    is_checked_out: false,
                }
            };
            let row = WorkRow {
                id: RowId::Work(git.id.clone()),
                git: Some(git),
                pull_request: Option::map(state, pull_request),
                makes_worktree: false,
                is_others: false,
                has_changed: false,
                is_reviewed: false,
            };
            row.is_done()
        };
        let [open, merged, closed] = [
            PullRequestState::Open,
            PullRequestState::Merged,
            PullRequestState::Closed,
        ]
        .map(Some);
        assert!(!row(None, false, false, None));
        assert!(row(None, true, false, None));
        assert!(!row(open, true, false, Some(0)), "GitHub has it open");
        for state in [merged, closed] {
            assert!(row(state, false, false, Some(0)));
            assert!(row(state, false, false, None));
            assert!(!row(state, false, false, Some(1)), "it goes on");
            assert!(!row(state, false, true, Some(0)), "it has changes");
        }
        assert!(row(merged, true, false, Some(2)), "git knows of all of it");
    }

    fn work(n: i64) -> ListedWork {
        let name = format!("refs/heads/b{n}");
        ListedWork {
            id: WorkId::Branch(name.clone()),
            name: WorkName::Branch(name),
            short: format!("b{n}"),
            worktree: None,
            is_this_windows: false,
            has_commits: false,
            is_default: false,
            title: None,
            stands_on: StandsOn {
                base: ReviewBase::Automatic,
                short: "main".to_string(),
                commit: None,
            },
            changed: 1_000 - n * 10,
            is_merged: false,
            has_changes: false,
            lines: None,
            content: None,
            read: ReadAt::default(),
        }
    }

    fn all(list: Vec<ListedWork>) -> Result<AllWork, ReviewError> {
        Ok(AllWork {
            is_all: true,
            repository: "/repo/.git".into(),
            list,
        })
    }

    /// Work with these lines, which were written with `state`.
    fn with_lines(n: i64, lines: &str, state: &str) -> ListedWork {
        ListedWork {
            has_commits: true,
            content: Some(WorkContent {
                lines: lines.to_string(),
                state: state.to_string(),
            }),
            ..work(n)
        }
    }

    /// The list of a window tab, with what is kept in `folder`.
    fn with_kept(cx: Scope, folder: &Path) -> (AllWorkData, KeptOfRepository) {
        let kept = AllKeptWork::new(folder.to_path_buf())
            .open_repository("Local".to_string(), "/repo/.git".into());
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.kept.set(Some(kept.clone()));
        data.follow_kept(cx);
        (data, kept)
    }

    /// The rows with a dot, and those with a box behind "|".
    fn signs(data: &AllWorkData) -> String {
        let rows = data.rows.get_untracked();
        let of = |is: fn(&WorkRow) -> bool| {
            let with = rows.iter().filter(|row| is(row));
            let names = with.map(|row| row.git.as_ref().unwrap().short.clone());
            names.collect::<Vec<_>>().join(" ")
        };
        format!(
            "{}|{}",
            of(|row| row.has_changed),
            of(|row| row.is_reviewed)
        )
    }

    #[test]
    fn the_rows_say_what_is_new_since_somebody_looked() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        let id = |n: i64| work(n).id;
        // The disk is read after the list has come, and the lines are told after both.
        data.receive(&all(vec![work(1), work(2)]), 1);
        assert_eq!(signs(&data), "|");
        kept.all().patch(Some(Vec::new()));
        let first = [with_lines(1, "l", "s"), with_lines(2, "m", "t")];
        receives(&data, &first, &[], 1);
        assert_eq!(signs(&data), "|", "the first lines");
        receives(&data, &[with_lines(3, "n", "u")], &[], 1);
        assert_eq!(signs(&data), "b3|", "it came later");
        // An amend, and then a base that goes on.
        receives(&data, &[with_lines(1, "l", "s2")], &[], 1);
        receives(&data, &[with_lines(1, "l2", "s2")], &[], 1);
        assert_eq!(signs(&data), "b3|");
        receives(&data, &[with_lines(1, "l3", "s3")], &[], 1);
        assert_eq!(signs(&data), "b1 b3|", "somebody wrote");

        // The work in front has none, and what comes meanwhile is seen.
        let of_tab = Rc::new(());
        let in_front = |kept: &KeptOfRepository| {
            let tab = Rc::downgrade(&of_tab);
            let (kept, id) = (kept.clone(), id(1));
            Some(InFront { tab, kept, id })
        };
        let of_another = AllKeptWork::new(disk.path().to_path_buf())
            .open_repository("Local".to_string(), "/other/.git".into());
        data.in_front.set(in_front(&of_another));
        assert_eq!(signs(&data), "b1 b3|", "the same name elsewhere");
        data.in_front.set(in_front(&kept));
        assert_eq!(signs(&data), "b3|");
        receives(&data, &[with_lines(1, "l4", "s4")], &[], 1);
        data.in_front.set(None);
        assert_eq!(signs(&data), "b3|");
        data.look(
            &id(3),
            Some((
                (&with_lines(3, "n", "u").content.unwrap()).into(),
                ReadAt::default(),
            )),
        );
        assert_eq!(signs(&data), "|");

        // A box goes with other lines, and is not of merged work, as a dot is not.
        let lines = with_lines(2, "m", "t").content.unwrap();
        kept.review(&id(2), Some((&lines).into()), None);
        assert_eq!(signs(&data), "|b2");
        let mut merged = with_lines(2, "m", "t9");
        merged.is_merged = true;
        receives(&data, &[merged.clone()], &[], 1);
        assert_eq!(signs(&data), "|");
        merged.content = with_lines(2, "o", "t10").content;
        receives(&data, &[merged], &[], 1);
        assert_eq!(signs(&data), "|");
        receives(&data, &[with_lines(2, "m", "t9")], &[], 1);
        assert_eq!(signs(&data), "|b2");
        cx.dispose();
    }

    #[test]
    fn work_has_a_dot_once_all_that_was_there_is_told() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        kept.all().patch(Some(Vec::new()));
        let mut first = all(vec![with_lines(1, "l", "s")]).unwrap();
        first.is_all = false;
        data.receive(&Ok(first), 1);
        data.receive_changes(&[with_lines(2, "m", "t")], &[], false, 1);
        data.show_what_came();
        assert_eq!(signs(&data), "|");
        data.receive_changes(&[], &[], true, 1);
        data.show_what_came();
        receives(&data, &[with_lines(3, "n", "u")], &[], 1);
        assert_eq!(signs(&data), "b3|");
        cx.dispose();
    }

    #[test]
    fn a_pull_request_that_came_has_a_dot() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        kept.all().patch(Some(Vec::new()));
        let both = vec![with_lines(1, "l", "s"), with_lines(2, "m", "t")];
        data.receive(&all(both), 1);
        let tells = |numbers: &[u64], branches: &[OfBranch], is_answered: bool| {
            let of = numbers.iter().map(|number| pull_request(*number, "ann"));
            let mut told = told(of.collect());
            told.answered = is_answered.then_some(1);
            data.receive_from_github(&[told], branches, "gh");
        };
        let [one, two] = [of_branch(1, 1), of_branch(2, 2)];
        // What GitHub tells first was there, also where it could not be asked at first.
        tells(&[], &[], false);
        tells(&[1], std::slice::from_ref(&one), true);
        assert_eq!(signs(&data), "|");
        let running = Checks {
            running: 1,
            ..Checks::default()
        };
        let mut checked = pull_request(1, "ann");
        checked.checks = running;
        checked.title = "Another".to_string();
        let mut github = told(vec![checked]);
        github.answered = Some(2);
        data.receive_from_github(&[github], std::slice::from_ref(&one), "gh");
        assert_eq!(signs(&data), "|", "a check and a title");
        tells(&[1, 2], &[one, two], true);
        assert_eq!(signs(&data), "b2|");
        data.look(&work(2).id, None);
        assert_eq!(signs(&data), "|");
        tells(&[1], &[of_branch(1, 1)], true);
        assert_eq!(signs(&data), "|", "one that went");
        cx.dispose();
    }

    fn read(began: i64, ended: i64) -> ReadAt {
        ReadAt { began, ended }
    }

    fn read_at(n: i64, lines: &str, read: ReadAt) -> ListedWork {
        ListedWork {
            read,
            ..with_lines(n, lines, lines)
        }
    }

    #[test]
    fn a_row_that_was_read_before_somebody_looked_has_no_dot() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        kept.all().patch(Some(Vec::new()));
        data.receive(&all(vec![work(1)]), 100);
        let id = work(1).id;
        let asked = || {
            let is_it = |sent: &ProxyRpc| {
                let ProxyRpc::Request(_, request) = sent else {
                    return false;
                };
                matches!(
                    request,
                    ProxyRequest::WorkFiles { id: of, has_files: false } if *of == id
                )
            };
            data.proxy.rx().try_iter().filter(is_it).count()
        };
        let looks = |lines: &str, read: ReadAt| {
            let content = with_lines(1, lines, lines).content.unwrap();
            data.look(&id, Some(((&content).into(), read)));
        };
        let gives = |lines: &str, read: ReadAt| {
            receives(&data, &[read_at(1, lines, read)], &[], 100);
            signs(&data)
        };
        assert_eq!(gives("a", read(10, 20)), "|", "at first");
        looks("a", read(21, 22));
        assert_eq!(asked(), 0, "it has what one looked at");
        let content = with_lines(1, "a", "other").content.unwrap();
        data.receive_content(&id, content, read(23, 24));
        looks("b", read(30, 35));
        assert_eq!(asked(), 0, "nobody sees the list");
        data.ask(Vec::new());
        receives(&data, &[], &[], 100);
        assert_eq!(asked(), 1);
        assert_eq!(signs(&data), "|", "the row is of before");
        assert_eq!(gives("late", read(21, 29)), "|", "and so is one on its way");
        assert_eq!(asked(), 0, "once for a look");
        assert_eq!(gives("c", read(28, 40)), "b1|", "written during the look");
        looks("c", read(41, 42));
        assert_eq!(gives("d", read(50, 51)), "b1|");
        // A tab can have read its lines long ago.
        looks("d", read(52, 53));
        looks("c", read(41, 42));
        assert_eq!(gives("d", read(60, 61)), "|");

        // The clock was at 200 seconds as one looked, and is at 100 now.
        looks("e", read(200_000, 200_001));
        assert_eq!(gives("f", read(100_000, 100_001)), "b1|", "set back");
        // It is there again, and the row is asked for anew.
        asked();
        receives(&data, &[], &[], 201);
        assert_eq!((signs(&data).as_str(), asked()), ("|", 1));
        assert_eq!(gives("f", read(201_000, 201_001)), "b1|");
        data.ask_no_more();
        asked();
        looks("g", read(202_000, 202_001));
        receives(&data, &[], &[], 203);
        assert_eq!(asked(), 0, "nobody sees the list any more");
        cx.dispose();
    }

    /// Its rows are those of before for a while.
    #[test]
    fn work_in_front_keeps_what_was_looked_at_over_an_old_row() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        kept.all().patch(Some(Vec::new()));
        data.receive(&all(vec![work(1)]), 100);
        let id = work(1).id;
        receives(&data, &[read_at(1, "a", read(10, 20))], &[], 100);
        let content = with_lines(1, "b", "b").content.unwrap();
        data.look(&id, Some(((&content).into(), read(30, 35))));
        let of_tab = Rc::new(());
        let tab = Rc::downgrade(&of_tab);
        data.in_front.set(Some(InFront { tab, kept, id }));
        receives(&data, &[read_at(2, "x", read(10, 20))], &[], 100);
        data.in_front.set(None);
        receives(&data, &[read_at(1, "b", read(40, 41))], &[], 100);
        assert_eq!(signs(&data), "b2|");
        cx.dispose();
    }

    #[test]
    fn a_panel_that_comes_back_does_not_ask_while_it_chooses_what_to_clean_up() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        let is_seen = cx.create_rw_signal(true);
        let is_cleaned = cx.create_rw_signal(false);
        data.ask_github_while(cx, move || is_seen.get());
        data.search_while(cx, move || is_seen.get() && !is_cleaned.get());
        data.shows_others.set(true);
        assert!(data.others_are_wanted());
        is_cleaned.set(true);
        assert!(!data.others_are_wanted());
        is_seen.set(false);
        is_seen.set(true);
        assert!(!data.others_are_wanted());
        cx.dispose();
    }

    /// Each has told what it knows, and one of them long ago.
    #[test]
    fn two_lists_of_one_repository_do_not_answer_each_other() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let (data, kept) = with_kept(cx, disk.path());
        kept.all().patch(Some(Vec::new()));
        let hidden = AllWorkData::new(cx, ProxyRpcHandler::new());
        hidden.kept.set(Some(kept.clone()));
        hidden.follow_kept(cx);
        for list in [&data, &hidden] {
            list.receive(&all(vec![with_lines(1, "l", "s")]), 1);
        }
        let github = told(Vec::new());
        receives(&data, &[with_lines(1, "l", "s2")], &[], 1);
        hidden.receive_from_github(std::slice::from_ref(&github), &[], "gh");
        receives(&data, &[with_lines(1, "l2", "s2")], &[], 1);
        assert_eq!(signs(&data), "|", "the other list knows less");
        hidden.receive_from_github(&[github], &[], "gh");
        assert_eq!(signs(&data), "|");
        receives(&data, &[with_lines(1, "l2", "s3")], &[], 1);
        assert_eq!(signs(&data), "|", "still what one looked at");
        cx.dispose();
    }

    #[test]
    fn the_proxy_looks_seldom_only_while_the_window_is_behind_another_app() {
        let _harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let cx = Scope::new();
        let proxy = ProxyRpcHandler::new();
        let data = AllWorkData::new(cx, proxy.clone());
        let sight = cx.create_rw_signal(Sight::Front);
        let told = || {
            let sent = proxy.rx().try_iter().filter_map(|sent| match sent {
                ProxyRpc::Notification(ProxyNotification::LookSeldom {
                    is_seldom,
                }) => Some(is_seldom),
                _ => None,
            });
            sent.collect::<Vec<_>>()
        };
        data.ask_while(cx, move || sight.get(), Vec::new);
        assert!(told().is_empty());
        sight.set(Sight::Behind);
        assert_eq!(told(), [true]);
        sight.set(Sight::Front);
        assert_eq!(told(), [false]);
        cx.dispose();
    }

    #[test]
    fn only_the_row_that_is_another_runs_again() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all((0..100).map(work).collect()), 1);
        let runs = Rc::new(RefCell::new(Vec::new()));
        let lists = Rc::new(RefCell::new(0));
        cx.enter(|| {
            let rows = data.rows;
            for id in rows.keys() {
                let runs = runs.clone();
                Effect::new(move |_| {
                    let git = rows.by_key(id.clone()).git().get().unwrap();
                    runs.borrow_mut().push(git.short);
                });
            }
            let lists = lists.clone();
            Effect::new(move |_| {
                rows.keys();
                *lists.borrow_mut() += 1;
            });
        });
        assert_eq!(runs.borrow().len(), 100);
        runs.borrow_mut().clear();

        data.receive(&all((0..100).map(work).collect()), 2);
        assert!(runs.borrow().is_empty(), "all is the same");
        let mut other = work(50);
        other.changed += 1;
        receives(&data, &[other.clone()], &[], 3);
        assert_eq!(*runs.borrow(), ["b50"]);
        assert_eq!(*lists.borrow(), 1, "in the same order");
        runs.borrow_mut().clear();

        other.changed = 2_000;
        other.lines = Some(ChangedLines {
            added: 1,
            removed: 0,
        });
        receives(&data, &[other.clone()], &[], 4);
        assert_eq!(*runs.borrow(), ["b50"], "it goes to the top");
        assert_eq!(*lists.borrow(), 2);
        assert_eq!(
            data.rows.keys()[..2],
            [50, 0].map(|n| RowId::Work(work(n).id))
        );
        runs.borrow_mut().clear();

        receives(&data, &[work(200)], &[work(1).id], 5);
        assert!(runs.borrow().is_empty(), "{:?}", runs.borrow());
        assert_eq!(data.rows.keys().len(), 100);
        assert!(!data.rows.contains_key(&RowId::Work(work(1).id)));
        assert_eq!(data.rows.keys().last(), Some(&RowId::Work(work(200).id)));
        cx.dispose();
    }

    /// Each tells of one branch, and there can be hundreds.
    #[test]
    fn many_notes_in_a_turn_make_the_rows_once() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all((0..100).map(work).collect()), 1);
        let made = Rc::new(Cell::new(0));
        cx.enter(|| {
            let (rows, made) = (data.rows, made.clone());
            Effect::new(move |_| {
                rows.keys();
                made.set(made.get() + 1);
            });
        });
        made.set(0);
        for n in 100..200 {
            data.receive_changes(&[work(n)], &[work(n - 100).id], true, 2);
        }
        assert_eq!(made.get(), 0, "not for each");
        data.show_what_came();
        assert_eq!(made.get(), 1);
        let ids: Vec<_> = (100..200).map(|n| RowId::Work(work(n).id)).collect();
        assert_eq!(data.rows.keys(), ids);
        data.show_what_came();
        assert_eq!(made.get(), 1);
        // The list itself has all that came before it.
        data.receive_changes(&[work(7)], &[], true, 3);
        data.receive(&all(vec![work(1), work(2)]), 4);
        made.set(0);
        data.show_what_came();
        assert_eq!((made.get(), data.rows.keys().len()), (0, 2));
        cx.dispose();
    }

    #[test]
    fn news_of_a_row_does_not_end_the_making_of_its_worktree() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        data.receive(&all(vec![work(1), work(2)]), 1);
        let id = RowId::Work(work(2).id);
        let now = || {
            let row = data.rows.by_key(id.clone()).get_untracked();
            (row.git.unwrap(), row.makes_worktree)
        };
        data.begin_worktree(&id, "refs/heads/b2");
        let mut newer = work(2);
        newer.changed = 2_000;
        receives(&data, &[newer.clone()], &[], 2);
        assert_eq!(now(), (newer, true));
        data.receive(&all(vec![work(1), work(2)]), 3);
        assert_eq!(now(), (work(2), true));
        data.end_worktree(&id, true);
        assert_eq!(now(), (work(2), false));
        cx.dispose();
    }

    /// git tells of the branch before anybody has looked which pull request is its, and before the
    /// worktree is whole.
    #[test]
    fn the_row_of_a_new_worktree_has_the_pull_request_it_is_made_for() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        let mut asked = pull_request(3, "ann");
        asked.asks_review = true;
        let github = [told(vec![asked])];
        data.receive_from_github(&github, &[], "gh");
        data.receive(&all(vec![work(1)]), 1);
        assert_eq!(shown(&data), ["b1", "#3"]);
        let id = RowId::PullRequest(PullRequestId {
            repository: told(Vec::new()).repository,
            number: 3,
        });
        let row = RowId::Work(work(2).id);

        // One that fails leaves a branch at the most.
        data.begin_worktree(&id, "refs/heads/b2");
        assert_eq!(shown(&data), ["b1", "#3"]);
        receives(&data, &[work(2)], &[], 2);
        assert_eq!(shown(&data), ["b1", "b2 #3"]);
        assert!(data.makes_worktree_of(&row), "Enter asks for no other");
        assert!(
            data.rows
                .by_key(row.clone())
                .makes_worktree()
                .get_untracked()
        );
        data.end_worktree(&id, false);
        assert_eq!(shown(&data), ["b1", "b2", "#3"]);

        data.begin_worktree(&id, "refs/heads/b2");
        // An answer from before does not know the branch.
        data.receive_from_github(&github, &[], "gh");
        assert_eq!(shown(&data), ["b1", "b2 #3"]);
        data.receive_from_github(&github, &[of_branch(2, 3)], "gh");
        assert!(data.makes_worktree_of(&row), "one that does ends nothing");
        data.receive_from_github(&github, &[], "gh");
        data.end_worktree(&id, true);
        data.receive_from_github(&github, &[], "gh");
        assert_eq!(shown(&data), ["b1", "b2 #3"]);
        assert!(!data.makes_worktree_of(&row));
        // Once one does, it goes by the answers alone.
        data.receive_from_github(&github, &[of_branch(2, 3)], "gh");
        assert_eq!(shown(&data), ["b1", "b2 #3"]);
        data.receive_from_github(&github, &[], "gh");
        assert_eq!(shown(&data), ["b1", "b2", "#3"]);
        cx.dispose();
    }

    /// GitHub's side tells of it with those that are open alone.
    #[test]
    fn the_row_of_a_new_worktree_has_the_pull_request_of_another_person() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        let github = [told(Vec::new())];
        data.receive_from_github(&github, &[], "gh");
        data.receive(&all(vec![work(1)]), 1);
        let repository = told(Vec::new()).repository;
        let answer = OpenPullRequests {
            pull_requests: vec![pull_request(4, "ann"), pull_request(3, "ann")],
            next: None,
        };
        data.receive_others(repository.clone(), None, Ok(answer));
        assert_eq!(shown(&data), ["b1", "#4", "#3"]);
        let number = 3;
        let id = RowId::PullRequest(PullRequestId { repository, number });
        data.begin_worktree(&id, "refs/heads/b2");
        receives(&data, &[work(2)], &[], 2);
        assert_eq!(shown(&data), ["b1", "b2 #3", "#4"]);
        assert_eq!(data.others.get_untracked().known, 1);
        // Who looks which one is of a branch knows it better.
        let answers = [of_branch(2, 4)];
        data.receive_from_github(&github, &answers, "gh");
        assert_eq!(shown(&data), ["b1", "b2 #4", "#3"]);
        cx.dispose();
    }

    #[test]
    fn a_folder_without_a_repository_has_no_rows() {
        let cx = Scope::new();
        let data = AllWorkData::new(cx, ProxyRpcHandler::new());
        assert_eq!(data.repository.get(), None);
        data.receive(&all(vec![work(1)]), 1);
        assert_eq!(data.repository.get(), Some(Ok("/repo/.git".into())));
        data.receive(&Err(ReviewError::NoRepository), 2);
        let none = Some(Err(ReviewError::NoRepository));
        assert_eq!(data.repository.get(), none);
        assert!(data.rows.keys().is_empty());
        cx.dispose();
    }
}
