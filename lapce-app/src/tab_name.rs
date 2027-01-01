//! What the tabs of a window are called.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView, ParentView,
    event::listener,
    reactive::{Memo, ReadSignal, RwSignal, SignalGet, SignalUpdate, SignalWith},
    unit::UnitExt,
    views::{Decorators, Label, Stack},
};

use crate::{
    app::tooltip_label,
    config::{LapceConfig, color::LapceColor},
    id::WindowTabId,
    panel::review_view::text_width,
    short_name::end_that_fits,
    title_name::PrName,
    window_tab::WindowTabData,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabName {
    /// The branch that is checked out, or else the folder.
    pub name: String,
    is_branch: bool,
    /// The folder of a branch, where another tab has the same name.
    pub folder: Option<String>,
    pr: Option<PrName>,
}

impl TabName {
    /// Those of tabs by their folder and their branch, tracked.
    pub fn all(tabs: &[Rc<WindowTabData>]) -> HashMap<WindowTabId, TabName> {
        let of = |tab: &Rc<WindowTabData>| {
            let folder = folder_of(&tab.workspace);
            let branch = tab.branch();
            let branch = branch.map(|name| with_machine(&tab.workspace, &name));
            (folder.unwrap_or_else(|| "New Tab".to_string()), branch)
        };
        let names = Self::from_tabs(tabs.iter().map(of).collect());
        let with_pr = |(tab, name): (&Rc<WindowTabData>, TabName)| {
            let pr = tab.pull_request().as_ref().map(PrName::from);
            (tab.window_tab_id, TabName { pr, ..name })
        };
        tabs.iter().zip(names).map(with_pr).collect()
    }

    fn from_tabs(tabs: Vec<(String, Option<String>)>) -> Vec<TabName> {
        let mut times = HashMap::new();
        for (folder, branch) in &tabs {
            *times
                .entry(branch.as_ref().unwrap_or(folder).clone())
                .or_insert(0) += 1;
        }
        let name = |(folder, branch): (String, Option<String>)| match branch {
            Some(name) => TabName {
                folder: (times[&name] > 1).then_some(folder),
                name,
                is_branch: true,
                pr: None,
            },
            None => TabName {
                name: folder,
                is_branch: false,
                folder: None,
                pr: None,
            },
        };
        tabs.into_iter().map(name).collect()
    }

    /// Under the pointer, for the folder at `path`.
    fn told(&self, path: &str) -> String {
        let name = self.is_branch.then(|| self.name.clone());
        let pr = self.pr.as_ref().map(PrName::said);
        let lines = [name, pr, Some(path.to_string())];
        lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
    }

    /// For a screen reader.
    pub fn said(&self) -> String {
        match &self.folder {
            Some(folder) => format!("{}, {folder}", self.name),
            None => self.name.clone(),
        }
    }
}

fn folder_of(workspace: &LapceWorkspace) -> Option<String> {
    let path = workspace.path.as_ref()?;
    let folder = path.file_name().unwrap_or(path.as_os_str());
    Some(with_machine(workspace, &folder.to_string_lossy()))
}

fn with_machine(workspace: &LapceWorkspace, name: &str) -> String {
    match &workspace.kind {
        LapceWorkspaceType::Local => name.to_string(),
        LapceWorkspaceType::RemoteSSH(remote) => format!("{name} [{remote}]"),
        #[cfg(windows)]
        LapceWorkspaceType::RemoteWSL(remote) => format!("{name} [{remote}]"),
    }
}

/// Between the name of a branch and its folder.
const GAP: f64 = 6.0;

/// The name as it is shown in a tab that has `room` for it and the folder.
fn shown(name: &TabName, room: f64, width: impl Fn(&str) -> f64) -> String {
    let folder = name.folder.as_deref();
    let of_folder = folder.map_or(0.0, |f| GAP + width(f).min(0.5 * room));
    end_that_fits(&name.name, room - of_folder, width).to_string()
}

/// The whole path of the folder of a tab.
pub fn path_of(workspace: &LapceWorkspace) -> Option<String> {
    let path = workspace.path.as_ref()?;
    Some(with_machine(workspace, &path.to_string_lossy()))
}

/// The name of a tab, with its whole branch and the path of its folder under the pointer.
pub struct TabNameView {
    name: Memo<TabName>,
    path: String,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl TabNameView {
    pub fn new(
        name: Memo<TabName>,
        workspace: &LapceWorkspace,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self {
            name,
            path: path_of(workspace).unwrap_or_default(),
            config,
        }
    }
}

impl IntoView for TabNameView {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self { name, path, config } = self;
        let has_folder = move || name.with(|name| name.folder.is_some());
        let room = RwSignal::new(f64::INFINITY);
        let shown = Memo::new(move |_| {
            let config = config.get();
            let width = |text: &str| text_width(text, &config);
            name.with(|name| shown(name, room.get(), width))
        });
        let words = Stack::horizontal()
            .children((
                Label::new(move || shown.get())
                    .style(|s| s.min_width(0.0).selectable(false).text_ellipsis()),
                Label::new(move || {
                    name.with(|name| name.folder.clone().unwrap_or_default())
                })
                .style(move |s| {
                    let color = config.get().color(LapceColor::EDITOR_DIM);
                    // The branch is cut before it is.
                    s.flex_shrink(0.0f32)
                        .max_width(50.pct())
                        .margin_left(GAP)
                        .color(color)
                        .selectable(false)
                        .text_ellipsis()
                        .apply_if(!has_folder(), |s| s.hide())
                }),
            ))
            .on_event_cont(listener::LayoutChanged, move |_, event| {
                let now = event.new_box.width();
                if room.get_untracked() != now {
                    room.set(now);
                }
            })
            .style(|s| s.min_width(0.0).width_full());
        match path.is_empty() {
            true => words.into_any(),
            false => tooltip_label(config, words, move || {
                name.with(|name| name.told(&path))
            })
            .style(|s| s.min_width(0.0).width_full())
            .into_any(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TabName, shown};
    use crate::title_name::{PrName, PrState};

    #[test]
    fn a_long_branch_loses_its_front_and_the_folder_keeps_its_room() {
        let shown = |name: &str, folder: Option<&str>, room: f64| {
            let folder = folder.map(str::to_string);
            let name = name.to_string();
            // Ten points for each letter.
            let name = TabName {
                name,
                is_branch: true,
                folder,
                pr: None,
            };
            shown(&name, room, |t| t.len() as f64 * 10.0)
        };
        let branch = "claude/ui/scroll";
        assert_eq!(shown(branch, None, 160.0), branch);
        assert_eq!(shown(branch, None, 159.0), "ui/scroll");
        assert_eq!(shown(branch, Some("floem"), 216.0), branch);
        assert_eq!(shown(branch, Some("floem"), 215.0), "ui/scroll");
        assert_eq!(shown(branch, Some("floem"), 145.0), "scroll");
        // A folder has no more than half.
        assert_eq!(
            shown(branch, Some("a-long-name-of-a-folder"), 192.0),
            "ui/scroll"
        );
        assert_eq!(
            shown(branch, Some("a-long-name-of-a-folder"), 191.0),
            "scroll"
        );
    }

    #[test]
    fn a_tab_has_the_name_of_its_branch_and_the_folder_where_two_are_the_same() {
        let names = |tabs: &[(&str, &str)]| -> Vec<String> {
            let of = |(folder, branch): &(&str, &str)| {
                let branch = Some(branch.to_string()).filter(|b| !b.is_empty());
                (folder.to_string(), branch)
            };
            let names = TabName::from_tabs(tabs.iter().map(of).collect());
            names.iter().map(TabName::said).collect()
        };
        assert_eq!(names(&[("lapce", "main")]), ["main"]);
        let two = [("lapce", "main"), ("work", "fix")];
        assert_eq!(names(&two), ["main", "fix"]);
        let same = [("lapce", "main"), ("work", "fix"), ("floem", "main")];
        assert_eq!(names(&same), ["main, lapce", "fix", "main, floem"]);
        // On no branch, and in no repository.
        let none = [("lapce", ""), ("floem", "main"), ("main", "")];
        assert_eq!(names(&none), ["lapce", "main, floem", "main"]);
    }

    #[test]
    fn the_whole_branch_is_over_the_path_under_the_pointer() {
        let told = |branch: Option<&str>| {
            let tab = ("lapce".to_string(), branch.map(str::to_string));
            TabName::from_tabs(vec![tab])[0].told("/work/lapce")
        };
        assert_eq!(told(Some("a/long/name")), "a/long/name\n/work/lapce");
        assert_eq!(told(None), "/work/lapce");
        let mut name =
            TabName::from_tabs(vec![("lapce".into(), Some("fix".into()))]);
        name[0].pr = Some(PrName {
            number: 12,
            state: PrState::Merged,
            title: "Mend it".to_string(),
        });
        assert_eq!(
            name[0].told("/work/lapce"),
            "fix\n#12, merged: Mend it\n/work/lapce"
        );
    }
}
