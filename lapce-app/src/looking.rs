//! What a person sees of the work of a window tab, which has no dot in the lists then.

use floem::reactive::{Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::{
    proxy::ProxyResponse,
    source_control::{WorkId, WorkName},
};

use crate::{
    id::WindowTabId,
    review::{
        kept_work::{Content, KeptOfRepository},
        work_id,
    },
    window_tab::WindowTabData,
};

/// The work that a person has in front.
#[derive(Clone)]
pub struct InFront {
    pub(crate) tab: WindowTabId,
    pub(crate) kept: KeptOfRepository,
    pub(crate) name: WorkName,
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
                Some((work_id(work), work.name.clone()))
            })
        });
        let of_all = self.all_work.in_front.clone();
        let tab = self.window_tab_id;
        cx.create_effect(move |was_seen: Option<bool>| {
            let is_seen = is_seen.get();
            let it = in_front.get().zip(kept.get());
            let it = it.map(|((_, name), kept)| InFront { tab, kept, name });
            // The next window can be in front before this one is not.
            let is_ours = || {
                of_all
                    .with_untracked(|it| it.as_ref().is_some_and(|it| it.tab == tab))
            };
            if is_seen || (was_seen == Some(true) && is_ours()) {
                of_all.set(it);
            }
            is_seen
        });
        let tab = self.clone();
        cx.create_effect(move |before: Option<Option<(WorkId, WorkName)>>| {
            let now = in_front.get();
            if let Some((id, name)) = before.flatten()
                && now.as_ref().is_none_or(|(_, now)| *now != name)
            {
                tab.look_once_more(id, name);
            }
            now
        });
        let (review, all_work) = (self.review.clone(), self.all_work.clone());
        cx.create_effect(move |_| {
            if is_read.get()
                && let Some((_, name)) = in_front.get()
            {
                all_work.look(&name, review.content());
            }
        });
    }

    /// Asks for what was there as the tab was left, unless Review has told it.
    fn look_once_more(&self, id: WorkId, name: WorkName) {
        let content = floem::reactive::Effect::untrack(|| self.review.content());
        if content.is_some() {
            return;
        }
        let all_work = self.all_work.clone();
        let send = self.scope.create_sender(move |content| {
            all_work.look(&name, Some(content));
        });
        self.common.proxy.work_files(id, false, move |answer| {
            if let Ok(ProxyResponse::WorkFiles { work: Some(work) }) = answer {
                send(Content::from(&work.content));
            }
        });
    }
}
