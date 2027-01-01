//! The box in the title: the folder, its branch, and the pull request of that.

use std::{rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView,
    event::listener,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    views::{Decorators, Label, Stack, Svg},
};
use lapce_rpc::github::{PullRequest, PullRequestState};

use crate::{
    app::tooltip_label,
    config::{LapceConfig, color::LapceColor, icon::LapceIcons},
    panel::review_view::text_width,
    short_name::end_that_fits,
    tab_name::path_of,
    window_tab::WindowTabData,
};

/// How a pull request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl From<&PullRequest> for PrState {
    fn from(pr: &PullRequest) -> Self {
        match pr.state {
            PullRequestState::Merged => Self::Merged,
            PullRequestState::Closed => Self::Closed,
            PullRequestState::Open if pr.is_draft => Self::Draft,
            PullRequestState::Open => Self::Open,
        }
    }
}

impl PrState {
    pub fn icon(self) -> &'static str {
        match self {
            Self::Open => LapceIcons::PULL_REQUEST,
            Self::Draft => LapceIcons::PULL_REQUEST_DRAFT,
            Self::Merged => LapceIcons::PULL_REQUEST_MERGED,
            Self::Closed => LapceIcons::PULL_REQUEST_CLOSED,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
        }
    }
}

/// What a name says of a pull request.
#[derive(Clone, Debug, PartialEq)]
pub struct PrName {
    pub number: u64,
    pub state: PrState,
    pub title: String,
}

impl From<&PullRequest> for PrName {
    fn from(pr: &PullRequest) -> Self {
        Self {
            number: pr.number,
            state: PrState::from(pr),
            title: pr.title.clone(),
        }
    }
}

impl PrName {
    /// "#4171, draft: Add a Review panel".
    pub fn said(&self) -> String {
        format!("#{}, {}: {}", self.number, self.state.word(), self.title)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct TitleName {
    /// With the machine that it is on.
    folder: String,
    branch: Option<String>,
    pr: Option<PrName>,
}

impl TitleName {
    /// Of what a window tab has open, tracked.
    fn read(tab: &WindowTabData) -> Self {
        let Some(folder) = tab.workspace.display() else {
            return Self {
                folder: "Open Folder".to_string(),
                branch: None,
                pr: None,
            };
        };
        Self {
            folder,
            branch: tab.branch(),
            pr: tab.pull_request().as_ref().map(PrName::from),
        }
    }

    /// Under the pointer, for the folder at `path`: as a window tab says it.
    fn told(&self, path: Option<&str>) -> String {
        let of_pr = self.pr.as_ref().map(PrName::said);
        let folder = path.unwrap_or(&self.folder);
        let lines = [self.branch.as_deref(), of_pr.as_deref(), Some(folder)];
        lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
    }

    /// For a screen reader.
    fn said(&self) -> String {
        let of_pr = self.pr.as_ref().map(PrName::said);
        let parts = [Some(&self.folder), self.branch.as_ref(), of_pr.as_ref()];
        let parts: Vec<_> =
            parts.into_iter().flatten().map(String::as_str).collect();
        parts.join(", ")
    }

    /// The folder and the branch in the room for them. The branch is cut first.
    fn shown(&self, room: f64, width: impl Fn(&str) -> f64) -> String {
        let Some(branch) = &self.branch else {
            return self.folder.clone();
        };
        let with = |branch: &str| format!("{} ({branch})", self.folder);
        let fits = |branch: &str| width(&with(branch)) <= room;
        let end = end_that_fits(branch, room, |branch| width(&with(branch)));
        if fits(end) {
            return with(end);
        }
        let letters: Vec<_> = end.char_indices().map(|(at, _)| at).collect();
        // The longest front that fits, and none is no branch at all.
        let few = letters.partition_point(|at| fits(&format!("{}…", &end[..*at])));
        match few {
            0 | 1 => self.folder.clone(),
            few => with(&format!("{}…", &end[..letters[few - 1]])),
        }
    }
}

/// Between the parts.
const GAP: f64 = 5.0;

/// Before the sign of the pull request, which belongs to its number.
const BEFORE_SIGN: f64 = 8.0;

/// At both ends.
const EDGE: f64 = 6.0;

/// Before the folder.
const AFTER_SEARCH: f64 = 10.0;

/// What the box says, between the sign of the search and the button of the folders.
pub struct TitleNameView {
    name: Memo<TitleName>,
    /// The whole path of the folder.
    path: Option<String>,
    folders: AnyView,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl TitleNameView {
    pub fn new(tab: Rc<WindowTabData>, folders: impl IntoView + 'static) -> Self {
        Self {
            config: tab.common.config,
            path: path_of(&tab.workspace),
            name: Memo::new(move |_| TitleName::read(&tab)),
            folders: folders.into_any(),
        }
    }

    /// For a screen reader.
    pub fn said(&self) -> impl Fn() -> String + Copy + 'static {
        let name = self.name;
        move || name.with(TitleName::said)
    }
}

impl IntoView for TitleNameView {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self {
            name,
            path,
            folders,
            config,
        } = self;
        let icon_size = move || config.with(|config| config.ui.icon_size() as f64);
        let [all, of_pr, of_folders] = [(); 3].map(|_| RwSignal::new(0.0));
        let measure = |view: AnyView, width: RwSignal<f64>| {
            view.on_event_cont(listener::LayoutChanged, move |_, event| {
                let now = event.new_box.width();
                if width.get_untracked() != now {
                    width.set(now);
                }
            })
        };
        let pr = Memo::new(move |_| {
            let pr = |name: &TitleName| {
                Some((name.pr.as_ref()?.number, name.pr.as_ref()?.state))
            };
            name.with(pr)
        });
        let shown = Memo::new(move |_| {
            let config = config.get();
            let of_pr = pr.with(Option::is_some).then(|| BEFORE_SIGN + of_pr.get());
            let others =
                2.0 * EDGE + icon_size() + AFTER_SEARCH + GAP + of_folders.get();
            // Before it is laid out there is no width.
            let room = match all.get() {
                0.0 => f64::INFINITY,
                all => all - others - of_pr.unwrap_or(0.0),
            };
            name.with(|name| name.shown(room, |text| text_width(text, &config)))
        });

        let search = Svg::new(move || config.get().ui_svg(LapceIcons::SEARCH))
            .style(move |s| {
                let size = icon_size() as f32;
                s.size(size, size)
                    .flex_shrink(0.0f32)
                    .margin_right(AFTER_SEARCH)
                    .color(config.get().color(LapceColor::LAPCE_ICON_ACTIVE))
            });
        let number = Stack::horizontal()
            .children((
                Svg::new(move || {
                    let state = pr.get().map_or(PrState::Open, |(_, state)| state);
                    config.get().ui_svg(state.icon())
                })
                .style(move |s| {
                    let size = icon_size() as f32;
                    s.size(size, size)
                        .flex_shrink(0.0f32)
                        .margin_right(GAP)
                        .color(config.get().color(LapceColor::PANEL_FOREGROUND))
                }),
                Label::new(move || {
                    let number = pr.get().map(|(number, _)| format!("#{number}"));
                    number.unwrap_or_default()
                })
                .style(|s| s.selectable(false)),
            ))
            .into_any();
        let number = measure(number, of_pr).style(move |s| {
            s.items_center()
                .flex_shrink(0.0f32)
                .margin_left(BEFORE_SIGN)
                .apply_if(pr.with(Option::is_none), |s| s.hide())
        });
        let words = Stack::horizontal()
            .children((
                Label::new(move || shown.get())
                    .style(|s| s.min_width(0.0).selectable(false).text_ellipsis()),
                number,
            ))
            .style(|s| s.items_center().min_width(0.0));
        let told = move || name.with(|name| name.told(path.as_deref()));
        let words = tooltip_label(config, words, told)
            .style(|s| s.min_width(0.0).margin_right(GAP));
        let folders = measure(folders, of_folders).style(|s| s.flex_shrink(0.0f32));
        let all_of_it = Stack::horizontal()
            .children((search, words, folders))
            .into_any();
        measure(all_of_it, all)
            .style(|s| {
                s.width_full()
                    .padding_horiz(EDGE)
                    .min_width(0.0)
                    .items_center()
                    .justify_center()
            })
            .into_any()
    }
}

#[cfg(test)]
mod tests {
    use lapce_rpc::github::{Checks, PullRequest, PullRequestState};

    use super::{PrName, PrState, TitleName};

    fn name(branch: Option<&str>, state: Option<PrState>) -> TitleName {
        TitleName {
            folder: "lapce".to_string(),
            branch: branch.map(str::to_string),
            pr: state.map(|state| PrName {
                number: 4171,
                state,
                title: "Add a Review panel".to_string(),
            }),
        }
    }

    #[test]
    fn a_draft_is_one_only_while_it_is_open() {
        let mut pr = PullRequest {
            number: 4171,
            url: String::new(),
            title: String::new(),
            state: PullRequestState::Open,
            is_draft: false,
            author: None,
            head: String::new(),
            head_commit: String::new(),
            head_repository: None,
            head_owner: None,
            base: String::new(),
            base_commit: String::new(),
            is_from_another: false,
            lines: None,
            updated: 0,
            checks: Checks::default(),
            asks_review: false,
            is_reviewed: false,
        };
        assert_eq!(PrState::from(&pr), PrState::Open);
        pr.is_draft = true;
        assert_eq!(PrState::from(&pr), PrState::Draft);
        pr.state = PullRequestState::Closed;
        assert_eq!(PrState::from(&pr), PrState::Closed);
        pr.state = PullRequestState::Merged;
        assert_eq!(PrState::from(&pr), PrState::Merged);
    }

    #[test]
    fn the_state_is_said_in_a_word() {
        let said = |state| name(Some("review-panel"), state).said();
        assert_eq!(
            said(Some(PrState::Draft)),
            "lapce, review-panel, #4171, draft: Add a Review panel"
        );
        for (state, word) in [
            (PrState::Open, "open"),
            (PrState::Merged, "merged"),
            (PrState::Closed, "closed"),
        ] {
            assert!(said(Some(state)).contains(&format!("#4171, {word}: Add")));
        }
        assert_eq!(said(None), "lapce, review-panel");
        assert_eq!(name(None, None).said(), "lapce");

        let told = |of: TitleName| of.told(Some("/work/lapce"));
        assert_eq!(
            told(name(Some("review-panel"), Some(PrState::Draft))),
            "review-panel\n#4171, draft: Add a Review panel\n/work/lapce"
        );
        assert_eq!(told(name(Some("fix"), None)), "fix\n/work/lapce");
        assert_eq!(name(None, None).told(None), "lapce");
    }

    #[test]
    fn the_branch_is_cut_before_the_folder() {
        // By letters.
        let shown = |branch, letters: usize| {
            let width = |text: &str| text.chars().count() as f64;
            name(branch, None).shown(letters as f64, width)
        };
        let whole = "lapce (ui/review-panel)";
        let long = Some("ui/review-panel");
        assert_eq!(shown(long, whole.len()), whole);
        assert_eq!(shown(long, whole.len() - 1), "lapce (review-panel)");
        assert_eq!(shown(long, 19), "lapce (review-pan…)");
        assert_eq!(shown(long, 10), "lapce (r…)");
        assert_eq!(shown(long, 9), "lapce");
        assert_eq!(shown(long, 3), "lapce", "the label cuts it");
        assert_eq!(shown(Some("größe"), 11), "lapce (gr…)");
        assert_eq!(shown(None, 3), "lapce");
    }
}
