//! The box of reviewed work in the list of all work, which Space sets and takes off.

use std::{
    borrow::Cow,
    cell::RefCell,
    path::PathBuf,
    rc::{Rc, Weak},
};

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_rpc::{
    RpcError,
    proxy::ProxyResponse,
    source_control::{ListedWork, ReadAt, WorkContent, WorkFiles, WorkId},
};

use crate::{
    all_work::{RowId, WorkRow},
    review::{
        all_marks::{WayBack, WorkMarks, changes_back},
        kept_work::{Content, FilesThen, KeptBefore, KeptOfRepository, Seen},
        reviewed::{ReviewedFiles, Whole},
    },
    window_tab::WindowTabData,
};

const NOT_HERE: &str = "Its lines are not here yet. Open it first.";
const HAS_CHANGED: &str =
    "It has changed. Press Space again to mark it as reviewed.";
const CANNOT_BE_COMPARED: &str = "Its changes can't be read, so nothing is marked.";

fn cannot_be_read(files: &[PathBuf], work: &WorkId) -> String {
    let which = match files {
        [file] => file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into(),
        _ => format!("{} files", files.len()),
    };
    let what = match work {
        WorkId::Branch(_) => "branch",
        WorkId::Worktree(_) => "worktree",
    };
    format!("{which} can't be read. Open the {what} to review its other files.")
}

/// A Space in the list.
struct Turned {
    number: u64,
    row: RowId,
    work: WorkId,
    did: Did,
}

enum Did {
    /// The files that the work has are asked for.
    Asked(Asked),
    /// A Review that is open makes the marks, or takes them off.
    Marks(AtWork),
    Kept(Box<IsKept>),
}

/// Gone with the Review that was to be done, and then nothing is waited for.
type AtWork = Weak<()>;

struct IsKept {
    kept: KeptOfRepository,
    before: KeptBefore,
    /// The number that this act has.
    act: u64,
    /// What it did to the marks of a Review that was open.
    marks: Vec<(WorkMarks, WayBack)>,
}

#[derive(Clone)]
struct Asked {
    what: Whole,
    /// The lines that the person has seen, in the row or in a Review since.
    lines: Vec<String>,
    /// Whether the row had any to see.
    is_counted: bool,
}

impl Asked {
    /// `looked` is what was read in a Review since the row was told.
    fn new(what: Whole, work: &ListedWork, looked: Option<String>) -> Self {
        let lines = work.content.iter().map(|of| of.lines.clone());
        let lines: Vec<_> = lines.chain(looked).collect();
        Self {
            what,
            // One without either can have a file that cannot be read.
            is_counted: work.lines.is_some() || !lines.is_empty(),
            lines,
        }
    }
}

/// Those of a list, the last one at the end.
#[derive(Clone, Default)]
pub(crate) struct TurnedBoxes(Rc<RefCell<AllTurned>>);

#[derive(Default)]
struct AllTurned {
    boxes: Vec<Turned>,
    number: u64,
    /// Work of which a Review still makes marks that are not wanted any more.
    ending: Vec<(WorkId, AtWork)>,
}

impl TurnedBoxes {
    /// Gives the number that the act goes by. Answers can come in another order.
    fn push(&self, row: RowId, work: WorkId, did: Did) -> u64 {
        let mut all = self.0.borrow_mut();
        all.number += 1;
        let number = all.number;
        all.boxes.push(Turned {
            number,
            row,
            work,
            did,
        });
        number
    }

    fn remove(&self, number: u64) -> Option<Turned> {
        let mut all = self.0.borrow_mut();
        let at = all.boxes.iter().position(|of| of.number == number)?;
        Some(all.boxes.remove(at))
    }

    fn is_ending(&self, work: &WorkId) -> bool {
        let all = &mut *self.0.borrow_mut();
        all.forget_gone();
        all.ending.iter().any(|(of, _)| of == work)
    }

    /// Whether the last act on `work` was still at work, which is none any more.
    fn end(&self, work: &WorkId) -> bool {
        let all = &mut *self.0.borrow_mut();
        all.forget_gone();
        let is_at_work =
            |of: &Turned| of.work == *work && !matches!(of.did, Did::Kept(_));
        let Some(at) = all.boxes.iter().position(is_at_work) else {
            return false;
        };
        all.end(at);
        true
    }

    /// Keeps what the question `number` brought, or gives why nothing is kept: these are not the lines
    /// that the person has seen, or a file can have no mark.
    fn keep(
        &self,
        number: u64,
        files: Result<Option<WorkFiles>, RpcError>,
        kept: Option<KeptOfRepository>,
        seen: Seen,
    ) -> Result<(), Cow<'static, str>> {
        let asked = self.0.borrow().boxes.iter().find_map(|of| match &of.did {
            Did::Asked(asked) if of.number == number => {
                Some((of.work.clone(), asked.clone()))
            }
            _ => None,
        });
        let Some((work, asked)) = asked else {
            return Ok(());
        };
        let Ok(files) = files else {
            self.remove(number);
            return Err(CANNOT_BE_COMPARED.into());
        };
        let (Some(files), Some(kept)) = (files, kept) else {
            self.remove(number);
            return Ok(());
        };
        let has_changed = |of: &WorkContent| !asked.lines.contains(&of.lines);
        if files.content.as_ref().is_some_and(has_changed) {
            self.remove(number);
            return match asked.is_counted {
                true => Err(HAS_CHANGED.into()),
                false => Ok(()),
            };
        }
        let unread = FilesThen::left_out(&files);
        if asked.what == Whole::Mark && !unread.is_empty() {
            self.remove(number);
            return Err(cannot_be_read(&unread, &work).into());
        }
        let Some(content) = &files.content else {
            self.remove(number);
            return Ok(());
        };
        let content = Content::from(content);
        let content = (asked.what == Whole::Mark).then_some(content);
        let before = kept.review(&work, content, Some(FilesThen::from_work(files)));
        kept.look([seen]);
        let act = kept.has_acted(&work);
        let did = Did::Kept(Box::new(IsKept {
            kept,
            before,
            act,
            marks: Vec::new(),
        }));
        self.did(number, did);
        Ok(())
    }

    /// Gives false if it was ended meanwhile.
    fn did(&self, number: u64, did: Did) -> bool {
        let mut all = self.0.borrow_mut();
        let of = all.boxes.iter_mut().find(|of| of.number == number);
        of.map(|of| of.did = did).is_some()
    }

    fn has_ended(&self, work: &WorkId) {
        self.0.borrow_mut().ending.retain(|(of, _)| of != work);
    }
}

impl AllTurned {
    fn end(&mut self, at: usize) {
        let ended = self.boxes.remove(at);
        if let Did::Marks(at_work) = ended.did {
            self.ending.push((ended.work, at_work));
        }
    }

    fn forget_gone(&mut self) {
        let is_there = |at_work: &AtWork| at_work.strong_count() > 0;
        self.boxes.retain(|of| match &of.did {
            Did::Marks(at_work) => is_there(at_work),
            _ => true,
        });
        self.ending.retain(|(_, at_work)| is_there(at_work));
    }
}

/// A Review that is open against its own base, and the marks of its work.
struct OpenReview {
    files: ReviewedFiles,
    marks: WorkMarks,
    content: Content,
    read: ReadAt,
}

impl WindowTabData {
    /// Sets the box of a row, or takes it off.
    pub fn turn_box(&self, row: &WorkRow) {
        if row.is_done() {
            return;
        }
        let Some(work) = &row.git else {
            self.all_work.note.set(Some(NOT_HERE.into()));
            return;
        };
        let Some(kept) = self.all_work.kept.get_untracked() else {
            return;
        };
        let turned = &self.all_work.turned;
        if turned.end(&work.id) || turned.is_ending(&work.id) {
            return;
        }
        let what = match row.is_reviewed {
            true => Whole::TakeOff,
            false => Whole::Mark,
        };
        // The row hears of what was read in its tab a little later. One that is newer says it all.
        let now = self.all_work.at_most_now();
        let looked = kept.looked(&work.id);
        let looked = looked.filter(|looked| looked.is_after(work.read, now));
        let looked = looked.and_then(|looked| looked.content);
        let asked = Asked::new(what, work, looked.map(|of| of.lines));
        let open = self
            .open_review_of(work)
            .filter(|open| asked.lines.contains(&open.content.lines));
        let is_begun = open.is_some_and(|open| {
            self.turn_open(row.id.clone(), &work.id, what, open, &kept)
        });
        if !is_begun {
            self.turn_closed(row.id.clone(), work, asked);
        }
    }

    /// A Review of `work` against its own base, in whichever window tab one is open.
    fn open_review_of(&self, work: &ListedWork) -> Option<OpenReview> {
        let repository = self.review.work_untracked()?.repository;
        let sending = &self.common.window_common.sending;
        sending.all_tabs(self.window_tab_id).find_map(|tab| {
            let its = tab.review.work_untracked()?;
            if tab.workspace.kind != self.workspace.kind
                || its.repository != repository
                || WorkId::from(&its) != work.id
            {
                return None;
            }
            let files = tab.common.marking.files.get_untracked()?;
            let (content, read) = files.content()?;
            Some(OpenReview {
                read,
                content,
                marks: files.marks()?,
                files,
            })
        })
    }

    /// Does it by the marks of a Review. Gives false if that is at work on all of them already.
    fn turn_open(
        &self,
        row: RowId,
        work: &WorkId,
        what: Whole,
        open: OpenReview,
        kept: &KeptOfRepository,
    ) -> bool {
        let OpenReview {
            files,
            marks,
            content,
            read,
        } = open;
        let before = kept.now(work);
        let all_work = self.all_work.clone();
        let (kept, work) = (kept.clone(), work.clone());
        let turned = all_work.turned.clone();
        let at_work = Rc::new(());
        let did = Did::Marks(Rc::downgrade(&at_work));
        let number = turned.push(row, work.clone(), did);
        let names = files.names();
        let its_files = files.clone();
        let is_begun = files.act_together(&names, what, move |came| {
            let _at_work = at_work;
            let turned = &all_work.turned;
            let act = kept.last_act(&work);
            let did = Did::Kept(Box::new(IsKept {
                kept: kept.clone(),
                before: before.clone(),
                act,
                marks: vec![(marks, came.way_back.clone())],
            }));
            if turned.did(number, did) {
                kept.look([all_work.seen(&work, Some((content, read)))]);
            } else {
                turned.has_ended(&work);
                kept.take_back(before);
                its_files.take_marks_back(came.way_back, |_| {});
            }
        });
        if !is_begun {
            turned.remove(number);
        }
        is_begun
    }

    /// Keeps what each file has now. The marks are made of that as a Review opens.
    fn turn_closed(&self, row: RowId, work: &ListedWork, asked: Asked) {
        let all_work = self.all_work.clone();
        let id = work.id.clone();
        let number = all_work.turned.push(row, id.clone(), Did::Asked(asked));
        let send = self.scope.create_sender(move |files: Result<_, RpcError>| {
            let now = files.as_ref().ok().and_then(|of: &Option<WorkFiles>| {
                let of = of.as_ref()?;
                let content = of.content.clone()?;
                Some((content, of.read))
            });
            let seen = now.as_ref().map(|(of, read)| (Content::from(of), *read));
            let seen = all_work.seen(&id, seen);
            let kept = all_work.kept.get_untracked();
            if let Err(why) = all_work.turned.keep(number, files, kept, seen) {
                all_work.note.set(Some(why));
            }
            if let Some((content, read)) = now {
                all_work.receive_content(&id, content, read);
            }
        });
        self.common
            .proxy
            .work_files(work.id.clone(), true, move |answer| {
                send(match answer {
                    Ok(ProxyResponse::WorkFiles { work }) => Ok(work),
                    Ok(_) => Ok(None),
                    Err(err) => {
                        tracing::error!("{err:?}");
                        Err(err)
                    }
                });
            });
    }

    /// Takes back what [`Self::turn_box`] did last, and gives its row. If something else was done to
    /// that work since, it does nothing, and forgets all that was done before that too.
    pub fn turn_box_back(&self) -> Option<RowId> {
        let turned = &self.all_work.turned;
        let last = {
            let all = &mut *turned.0.borrow_mut();
            all.forget_gone();
            let at = all.boxes.len().checked_sub(1)?;
            match all.boxes[at].did {
                Did::Kept(_) => all.boxes.pop()?,
                Did::Asked(_) | Did::Marks(_) => {
                    let row = all.boxes[at].row.clone();
                    all.end(at);
                    return Some(row);
                }
            }
        };
        let Turned { row, work, did, .. } = last;
        let Did::Kept(is_kept) = did else {
            return None;
        };
        let IsKept {
            kept,
            before,
            act,
            mut marks,
        } = *is_kept;
        if kept.last_act(&work) != act || !self.all_work.is_told(&work) {
            turned.0.borrow_mut().boxes.clear();
            return None;
        }
        let of_row = self.all_work.rows.by_key(row.clone());
        let open = of_row.try_get_untracked().and_then(|row| row.git);
        let open = open.and_then(|work| self.open_review_of(&work));
        marks.extend(kept.take_back(before));
        for (marks, way_back) in marks {
            match &open {
                // It knows the names that the files have now.
                Some(open) if open.marks.is_same(&marks) => {
                    open.files.take_marks_back(way_back, |_| {});
                }
                _ => marks.take_back(changes_back(way_back), |_| {}),
            }
        }
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use floem::reactive::{Scope, SignalWith};
    use lapce_rpc::source_control::{
        ChangedLines, FileDiff, ListedWork, ReadAt, ReviewBase, StandsOn,
        WorkContent, WorkFile, WorkFiles, WorkId, WorkName,
    };

    use super::{Asked, Did, HAS_CHANGED, TurnedBoxes, cannot_be_read};
    use crate::{
        all_work::RowId,
        review::{
            kept_work::{
                AllKeptWork, KeptOfRepository, KeptWork, PullRequestThen, Seen,
            },
            reviewed::Whole,
        },
    };

    fn work(name: &str) -> ListedWork {
        let branch = format!("refs/heads/{name}");
        ListedWork {
            id: WorkId::Branch(branch.clone()),
            name: WorkName::Branch(branch),
            short: name.to_string(),
            worktree: None,
            changed: 0,
            title: None,
            stands_on: StandsOn {
                base: ReviewBase::Automatic,
                short: "main".to_string(),
                commit: None,
            },
            has_commits: true,
            has_changes: false,
            is_merged: false,
            is_default: false,
            is_this_windows: false,
            lines: None,
            content: None,
            read: ReadAt::default(),
        }
    }

    fn files(lines: &str) -> Option<WorkFiles> {
        Some(WorkFiles {
            content: Some(WorkContent {
                lines: lines.to_string(),
                state: String::new(),
            }),
            read: ReadAt::default(),
            root: "/repo".into(),
            commit: None,
            head: None,
            files: Vec::new(),
        })
    }

    fn reviewed(kept: &KeptOfRepository) -> Vec<String> {
        let names = ["a", "b"].into_iter();
        let has = |name: &&str| {
            kept.all().with_untracked(|all| {
                let one = KeptWork::find(all.as_ref()?, &work(name).id)?;
                one.reviewed.as_ref()?.content.as_ref().map(|_| ())
            })
        };
        let with = names.filter(|name| has(name).is_some());
        with.map(str::to_string).collect()
    }

    #[test]
    fn a_row_without_lines_and_content_shows_nothing_that_can_be_another_since() {
        let content = files("seen").unwrap().content;
        let lines = Some(ChangedLines {
            added: 1,
            removed: 0,
        });
        let row = |lines, content| ListedWork {
            lines,
            content,
            ..work("a")
        };
        for (row, looked, is_counted) in [
            (row(None, None), None, false),
            (row(lines, None), None, true),
            (row(None, content), None, true),
            (row(None, None), Some("seen".to_string()), true),
        ] {
            let has_content = row.content.is_some() || looked.is_some();
            let asked = Asked::new(Whole::Mark, &row, looked);
            assert_eq!(asked.is_counted, is_counted);
            let seen = asked.lines.iter().any(|lines| lines == "seen");
            assert_eq!(seen, has_content);
        }
    }

    #[test]
    fn answers_can_come_in_another_order_than_the_questions() {
        let disk = tempfile::tempdir().unwrap();
        let cx = Scope::new();
        let kept = cx.enter(|| {
            AllKeptWork::new(disk.path().to_path_buf())
                .open_repository("Local".to_string(), "/repo/.git".into())
        });
        kept.all().patch(Some(Vec::new()));
        let turned = TurnedBoxes::default();
        let ask = |name: &str| {
            let id = work(name).id;
            let lines = [name, "of now", "of before"].map(str::to_string);
            let asked = Asked {
                what: Whole::Mark,
                lines: lines.to_vec(),
                is_counted: true,
            };
            turned.push(RowId::Work(id.clone()), id, Did::Asked(asked))
        };
        let keep = |number: u64, lines: Option<&str>| {
            let seen = Seen {
                id: work("a").id,
                content: None,
                read_at: 0,
                pull_request: PullRequestThen::NotTold,
            };
            let files = lines.and_then(files);
            turned.keep(number, Ok(files), Some(kept.clone()), seen)
        };
        let last = || turned.0.borrow().boxes.last().map(|of| of.row.clone());

        let [a, b] = ["a", "b"].map(ask);
        assert_eq!(keep(b, Some("b")), Ok(()));
        assert_eq!(reviewed(&kept), ["b"]);
        assert_eq!(keep(a, Some("a")), Ok(()));
        assert_eq!(reviewed(&kept), ["a", "b"]);
        assert_eq!(last(), Some(RowId::Work(work("b").id)), "for u");
        kept.review(&work("a").id, None, None);
        kept.review(&work("b").id, None, None);

        // Space, Space and Space again, with the first answer at the end.
        let first = ask("a");
        assert!(turned.end(&work("a").id));
        assert!(!turned.end(&work("a").id));
        assert_eq!(keep(first, Some("a")), Ok(()));
        assert!(reviewed(&kept).is_empty());
        let count = turned.0.borrow().boxes.len();
        let second = ask("a");
        assert!(turned.end(&work("a").id));
        let third = ask("a");
        assert_eq!(keep(third, Some("of now")), Ok(()));
        assert_eq!(keep(second, Some("of before")), Ok(()));
        let is_of_now = kept.all().with_untracked(|all| {
            let one = KeptWork::find(all.as_ref().unwrap(), &work("a").id);
            let content = one.unwrap().reviewed.as_ref().unwrap().content.clone();
            content.unwrap().lines == "of now"
        });
        assert!(is_of_now);
        assert_eq!(turned.0.borrow().boxes.len(), count + 1);

        // Lines that nobody has seen.
        let other = ask("b");
        assert_eq!(keep(other, Some("written since")), Err(HAS_CHANGED.into()));
        assert_eq!(reviewed(&kept), ["a"]);
        assert_eq!(turned.0.borrow().boxes.len(), count + 1);

        // A file that cannot be read has no mark.
        let of_files = |what: Whole, names: &[&str]| {
            let id = work("b").id;
            let lines = vec!["b".to_string()];
            let asked = Did::Asked(Asked {
                what,
                lines,
                is_counted: true,
            });
            let number = turned.push(RowId::Work(id.clone()), id, asked);
            let mut files = files("b").unwrap();
            files.files.extend(names.iter().map(|name| WorkFile {
                diff: FileDiff::Added(format!("/repo/src/{name}").into()),
                texts: None,
                not_committed: None,
            }));
            let seen = Seen {
                id: work("b").id,
                content: None,
                read_at: 0,
                pull_request: PullRequestThen::NotTold,
            };
            turned.keep(number, Ok(Some(files)), Some(kept.clone()), seen)
        };
        let rest = "can't be read. Open the branch to review its other files.";
        for (names, which) in [
            (&["closed.rs"][..], "closed.rs"),
            (&["a", "b", "c"], "3 files"),
        ] {
            let why = format!("{which} {rest}");
            assert_eq!(of_files(Whole::Mark, names), Err(why.into()));
        }
        let id = WorkId::Worktree("/tree".into());
        let why = "a can't be read. Open the worktree to review its other files.";
        assert_eq!(cannot_be_read(&["/tree/a".into()], &id), why);
        assert_eq!(reviewed(&kept), ["a"]);
        assert_eq!(turned.0.borrow().boxes.len(), count + 1);
        assert_eq!(of_files(Whole::TakeOff, &["closed.rs"]), Ok(()));
        assert_eq!(turned.0.borrow().boxes.len(), count + 2);

        // Nothing was counted yet, and is now.
        let asked = Asked {
            what: Whole::Mark,
            lines: Vec::new(),
            is_counted: false,
        };
        let id = work("b").id;
        let number = turned.push(RowId::Work(id.clone()), id, Did::Asked(asked));
        assert_eq!(keep(number, Some("b")), Ok(()));
        assert_eq!(reviewed(&kept), ["a"]);

        // One that brings nothing leaves nothing to take back.
        let gone = ask("b");
        assert_eq!(keep(gone, None), Ok(()));
        assert_eq!(turned.0.borrow().boxes.len(), count + 2);
        cx.dispose();
    }
}
