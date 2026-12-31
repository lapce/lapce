//! The box of reviewed work in the list of all work, which Space sets and takes off.

use std::{cell::RefCell, rc::Rc};

use floem::reactive::{SignalGet, SignalUpdate};
use lapce_rpc::{
    proxy::ProxyResponse,
    source_control::{ListedWork, WorkFiles, WorkId, WorkName},
};

use crate::{
    all_work::{RowId, WorkRow},
    review::{
        all_marks::{MarkChange, WayBack, WorkMarks},
        kept_work::{Content, FilesThen, KeptOfRepository, ReviewedBefore},
        reviewed::{ReviewedFiles, Whole},
    },
    window_tab::WindowTabData,
};

const NOT_HERE: &str = "Its lines are not here yet. Open it first.";

/// A box that a person has set or taken off, and what takes that back.
struct Turned {
    row: RowId,
    did: Did,
}

enum Did {
    /// The files that the work has are asked for with this number.
    Asked {
        number: u64,
        work: WorkId,
        name: WorkName,
        what: Whole,
    },
    Kept {
        before: ReviewedBefore,
        /// What it did to the marks of a Review that was open.
        marks: Vec<(WorkMarks, WayBack)>,
    },
}

/// Those of a list, the last one at the end.
#[derive(Clone, Default)]
pub(crate) struct TurnedBoxes(Rc<RefCell<AllTurned>>);

#[derive(Default)]
struct AllTurned {
    boxes: Vec<Turned>,
    asked: u64,
}

impl TurnedBoxes {
    /// Gives the number of the question. Answers can come in another order.
    fn ask(&self, row: RowId, work: &ListedWork, what: Whole) -> u64 {
        let mut all = self.0.borrow_mut();
        all.asked += 1;
        let number = all.asked;
        let did = Did::Asked {
            number,
            work: work.id.clone(),
            name: work.name.clone(),
            what,
        };
        all.boxes.push(Turned { row, did });
        number
    }

    /// Whether the box of `work` was still asked about, which it is no more.
    fn stop_asking(&self, work: &WorkId) -> bool {
        let mut all = self.0.borrow_mut();
        let is_it = |of: &Turned| matches!(&of.did, Did::Asked { work: of, .. } if of == work);
        let at = all.boxes.iter().position(is_it);
        at.map(|at| all.boxes.remove(at)).is_some()
    }

    /// Keeps what question `number` brought, unless that was taken back meanwhile.
    fn keep(
        &self,
        number: u64,
        files: Option<WorkFiles>,
        kept: Option<KeptOfRepository>,
    ) {
        let mut all = self.0.borrow_mut();
        let of_it = |of: &Turned| match &of.did {
            Did::Asked {
                number: of,
                name,
                what,
                ..
            } if *of == number => Some((name.clone(), *what)),
            _ => None,
        };
        let asked = all.boxes.iter().enumerate();
        let mut asked = asked.filter_map(|(at, of)| Some((at, of_it(of)?)));
        let Some((at, (name, what))) = asked.next() else {
            return;
        };
        let (Some(files), Some(kept)) = (files, kept) else {
            all.boxes.remove(at);
            return;
        };
        drop(all);
        let content = Content::from(&files.content);
        let content = (what == Whole::Mark).then_some(content);
        let before = kept.review(&name, content, Some(FilesThen::from_work(files)));
        let marks = Vec::new();
        self.0.borrow_mut().boxes[at].did = Did::Kept { before, marks };
    }

    fn push(&self, row: RowId, did: Did) {
        self.0.borrow_mut().boxes.push(Turned { row, did });
    }
}

impl WindowTabData {
    /// Sets the box of a row, or takes it off.
    pub(crate) fn turn_box(&self, row: &WorkRow) {
        if row.is_done() {
            return;
        }
        let Some(work) = &row.git else {
            self.all_work.note.set(Some(NOT_HERE));
            return;
        };
        let (Some(content), Some(kept)) =
            (&work.content, self.all_work.kept.get_untracked())
        else {
            return;
        };
        self.all_work.look(&work.name, Some(Content::from(content)));
        if self.all_work.turned.stop_asking(&work.id) {
            return;
        }
        let what = match row.is_reviewed {
            true => Whole::TakeOff,
            false => Whole::Mark,
        };
        let Some((files, marks)) = self.open_review_of(work) else {
            return self.turn_closed(row.id.clone(), work, what);
        };
        let before = kept.reviewed_now(&work.name);
        let (row, turned) = (row.id.clone(), self.all_work.turned.clone());
        files.act_together(&files.names(), what, move |came| {
            let marks = vec![(marks, came.way_back)];
            turned.push(row, Did::Kept { before, marks });
        });
    }

    /// The files of a Review of `work` against its own base, in whichever window tab one is open.
    fn open_review_of(
        &self,
        work: &ListedWork,
    ) -> Option<(ReviewedFiles, WorkMarks)> {
        let repository = self.review.work_untracked()?.repository;
        let sending = &self.common.window_common.sending;
        sending.all_tabs(self.window_tab_id).find_map(|tab| {
            let its = tab.review.work_untracked()?;
            if tab.workspace.kind != self.workspace.kind
                || its.repository != repository
                || its.name != work.name
            {
                return None;
            }
            let files = tab.common.marking.files.get_untracked()?;
            files.content()?;
            let marks = files.marks()?;
            Some((files, marks))
        })
    }

    /// Keeps what each file has now. The marks are made of that as a Review opens.
    fn turn_closed(&self, row: RowId, work: &ListedWork, what: Whole) {
        let (turned, kept) = (self.all_work.turned.clone(), self.all_work.kept);
        let number = turned.ask(row, work, what);
        let send = self.scope.create_sender(move |files: Option<WorkFiles>| {
            turned.keep(number, files, kept.get_untracked());
        });
        self.common
            .proxy
            .work_files(work.id.clone(), true, move |answer| {
                send(match answer {
                    Ok(ProxyResponse::WorkFiles { work }) => work,
                    Ok(_) => None,
                    Err(err) => {
                        tracing::error!("{err:?}");
                        None
                    }
                });
            });
    }

    /// Takes back what [`Self::turn_box`] did last, and gives its row.
    pub(crate) fn turn_box_back(&self) -> Option<RowId> {
        let last = self.all_work.turned.0.borrow_mut().boxes.pop()?;
        let Turned { row, did } = last;
        let Did::Kept { before, mut marks } = did else {
            return Some(row);
        };
        let kept = self.all_work.kept.get_untracked()?;
        let of_row = self.all_work.rows.by_key(row.clone());
        let open = of_row.try_get_untracked().and_then(|row| row.git);
        let open = open.and_then(|work| self.open_review_of(&work));
        marks.extend(kept.take_back(before));
        for (marks, way_back) in marks {
            match &open {
                // It knows the names that the files have now.
                Some((files, of)) if of.is_same(&marks) => {
                    files.take_marks_back(way_back, |_| {});
                }
                _ => {
                    let changes = way_back
                        .into_iter()
                        .map(|(name, act)| MarkChange::new(name, None, act));
                    marks.take_back(changes.collect(), |_| {});
                }
            }
        }
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use floem::reactive::{Scope, SignalWith};
    use lapce_rpc::source_control::{
        ListedWork, ReviewBase, StandsOn, WorkContent, WorkFiles, WorkId, WorkName,
    };

    use super::TurnedBoxes;
    use crate::{
        all_work::RowId,
        review::{
            kept_work::{AllKeptWork, KeptOfRepository, KeptWork},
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
        }
    }

    fn files(lines: &str) -> Option<WorkFiles> {
        Some(WorkFiles {
            content: WorkContent {
                lines: lines.to_string(),
                state: String::new(),
            },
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
                let one = KeptWork::find(all.as_ref()?, &work(name).name)?;
                one.reviewed.as_ref()?.content.as_ref().map(|_| ())
            })
        };
        let with = names.filter(|name| has(name).is_some());
        with.map(str::to_string).collect()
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
            let work = work(name);
            turned.ask(RowId::Work(work.id.clone()), &work, Whole::Mark)
        };
        let last = || turned.0.borrow().boxes.last().map(|of| of.row.clone());

        let [a, b] = ["a", "b"].map(ask);
        turned.keep(b, files("b"), Some(kept.clone()));
        assert_eq!(reviewed(&kept), ["b"]);
        turned.keep(a, files("a"), Some(kept.clone()));
        assert_eq!(reviewed(&kept), ["a", "b"]);
        assert_eq!(last(), Some(RowId::Work(work("b").id)), "for u");
        kept.review(&work("a").name, None, None);
        kept.review(&work("b").name, None, None);

        // Space, Space and Space again, with the first answer at the end.
        let first = ask("a");
        assert!(turned.stop_asking(&work("a").id));
        assert!(!turned.stop_asking(&work("a").id));
        turned.keep(first, files("a"), Some(kept.clone()));
        assert!(reviewed(&kept).is_empty());
        let count = turned.0.borrow().boxes.len();
        let second = ask("a");
        assert!(turned.stop_asking(&work("a").id));
        let third = ask("a");
        turned.keep(third, files("of now"), Some(kept.clone()));
        turned.keep(second, files("of before"), Some(kept.clone()));
        let is_of_now = kept.all().with_untracked(|all| {
            let one = KeptWork::find(all.as_ref().unwrap(), &work("a").name);
            let content = one.unwrap().reviewed.as_ref().unwrap().content.clone();
            content.unwrap().lines == "of now"
        });
        assert!(is_of_now);
        assert_eq!(turned.0.borrow().boxes.len(), count + 1);

        // One that brings nothing leaves nothing to take back.
        let gone = ask("b");
        turned.keep(gone, None, Some(kept.clone()));
        assert_eq!(turned.0.borrow().boxes.len(), count + 1);
        cx.dispose();
    }
}
