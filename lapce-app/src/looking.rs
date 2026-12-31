//! What a person sees of the work of a window tab, which has no dot in the lists then.

use std::rc::{Rc, Weak};

use floem::reactive::{Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::{
    proxy::ProxyResponse,
    source_control::{ReadAt, WorkId},
};

use crate::{
    all_work::WorkRow,
    command::InternalCommand,
    review::kept_work::{Content, KeptOfRepository},
    window_tab::WindowTabData,
};

/// The work that a person has in front.
#[derive(Clone)]
pub struct InFront {
    /// Gone with the tab, and then nothing is in front there.
    pub(crate) tab: Weak<()>,
    pub(crate) kept: KeptOfRepository,
    pub(crate) id: WorkId,
}

impl WindowTabData {
    /// Keeps the work of this tab as looked at while a person has the tab in front.
    pub(crate) fn follow_looking(&self, cx: Scope) {
        let kept = self.all_work.kept;
        let work = {
            let review = self.review.clone();
            cx.create_memo(move |_| review.work().flatten())
        };
        let repository = cx.create_memo(move |_| {
            work.with(|work| Some(work.as_ref()?.repository.clone()))
        });
        let machine = self.common.workspace.kind.to_string();
        let of_all = self.common.window_common.kept_work.clone();
        cx.create_effect(move |_| {
            let open = |of| of_all.open_repository(machine.clone(), of);
            kept.set(repository.get().map(open));
        });
        let is_read = cx.create_memo(move |_| {
            kept.with(|kept| {
                kept.as_ref()
                    .is_some_and(|kept| kept.all().with(Option::is_some))
            })
        });
        // Before the rows follow it, or a branch that was renamed has a dot for a moment.
        cx.create_effect(move |_| {
            if is_read.get()
                && let (Some(kept), Some(work)) = (kept.get(), work.get())
            {
                kept.carry(&work);
            }
        });
        self.all_work.follow_kept(cx);

        let is_tab_in_front = self.is_in_front;
        let is_window_in_front = self.common.window_common.is_in_front;
        let is_seen = cx
            .create_memo(move |_| is_tab_in_front.get() && is_window_in_front.get());
        let in_front = cx.create_memo(move |_| {
            let is_seen = is_seen.get();
            work.with(|work| {
                let work = work.as_ref().filter(|_| is_seen)?;
                Some(WorkId::from(work))
            })
        });
        let of_all = self.all_work.in_front.clone();
        let of_tab = Rc::new(());
        cx.create_effect(move |_| {
            let tab = Rc::downgrade(&of_tab);
            if is_seen.get() {
                let it = in_front.get().zip(kept.get());
                of_all.set(it.map(|(id, kept)| InFront { tab, kept, id }));
                return;
            }
            // The next window can be in front before this one is not.
            let is_ours = of_all.with_untracked(|it| {
                it.as_ref().is_some_and(|it| it.tab.ptr_eq(&tab))
            });
            if is_ours {
                of_all.set(None);
            }
        });
        let (review, has_saved) =
            (self.review.clone(), self.common.has_saved.clone());
        cx.create_effect(move |_| {
            if review.content().is_some() {
                has_saved.set(false);
            }
        });
        let tab = self.clone();
        cx.create_effect(move |before: Option<Option<WorkId>>| {
            let now = in_front.get();
            if let Some(id) = before.flatten()
                && now.as_ref() != Some(&id)
            {
                tab.look_once_more(id);
            }
            now
        });
        let (review, all_work) = (self.review.clone(), self.all_work.clone());
        cx.create_effect(move |_| {
            if is_read.get()
                && let Some(id) = in_front.get()
            {
                all_work.look(&id, review.content());
            }
        });
    }

    /// Opens the page of the pull request of `row`, which shows what the work has.
    pub fn view_on_github(&self, row: &WorkRow) {
        if let Some(work) = &row.git {
            let content = work.content.as_ref();
            let content = content.map(|of| (Content::from(of), work.read));
            self.all_work.look(&work.id, content);
        }
        if let Some(pr) = &row.pull_request {
            let uri = pr.of.url.clone();
            let command = self.common.internal_command;
            command.send(InternalCommand::OpenWebUri { uri });
        }
    }

    /// Asks for what was there as the tab was left, unless Review has told it. Of a file that was just
    /// saved here it has not yet.
    fn look_once_more(&self, id: WorkId) {
        let content = floem::reactive::Effect::untrack(|| self.review.content());
        if content.is_some() && !self.common.has_saved.take() {
            return;
        }
        let all_work = self.all_work.clone();
        let of = id.clone();
        let send = self.scope.create_sender(move |content: (Content, ReadAt)| {
            all_work.look(&of, Some(content));
        });
        self.common.proxy.work_files(id, false, move |answer| {
            if let Ok(ProxyResponse::WorkFiles { work: Some(work) }) = answer
                && let Some(content) = &work.content
            {
                send((Content::from(content), work.read));
            }
        });
    }
}
