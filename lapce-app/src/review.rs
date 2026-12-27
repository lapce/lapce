//! What the window's workspace is reviewed against, and what the proxy says of that.

use floem::reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
use lapce_rpc::{
    proxy::ProxyRpcHandler,
    source_control::{Review, ReviewBase, ReviewError},
};

#[derive(Clone)]
pub struct ReviewData {
    base: RwSignal<Option<ReviewBase>>,
    review: RwSignal<Option<Result<Review, ReviewError>>>,
    proxy: ProxyRpcHandler,
}

impl ReviewData {
    pub fn new(cx: Scope, proxy: ProxyRpcHandler) -> Self {
        Self {
            base: cx.create_rw_signal(None),
            review: cx.create_rw_signal(None),
            proxy,
        }
    }

    /// What is reviewed against, or None while there is no review.
    pub fn base(&self) -> Option<ReviewBase> {
        self.base.get()
    }

    /// None until the first answer for the base has come.
    pub fn review(&self) -> Option<Result<Review, ReviewError>> {
        self.review.get()
    }

    /// Reviews against `base`, or ends the review.
    pub fn set_base(&self, base: Option<ReviewBase>) {
        if self.base.with_untracked(|now| *now == base) {
            return;
        }
        self.review.set(None);
        self.base.set(base.clone());
        self.proxy.review(base);
    }

    /// Takes an answer of the proxy, which can be to a base that was left since.
    pub fn receive(&self, base: &ReviewBase, review: &Result<Review, ReviewError>) {
        if self.base.with_untracked(|now| now.as_ref() == Some(base)) {
            self.review.set(Some(review.clone()));
        }
    }
}
