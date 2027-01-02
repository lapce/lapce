//! What the tabs of a window are called.

use std::{rc::Rc, sync::Arc};

use floem::{
    AnyView, IntoView,
    reactive::ReadSignal,
    views::{Decorators, Label},
};

use crate::{
    app::tooltip_label,
    config::LapceConfig,
    title_name::PrName,
    window_tab::WindowTabData,
    workspace::{LapceWorkspace, LapceWorkspaceType},
};

/// The name of the folder, or what a tab without one is called.
pub fn name_of(workspace: &LapceWorkspace) -> String {
    let Some(path) = &workspace.path else {
        return "New Tab".to_string();
    };
    let folder = path.file_name().unwrap_or(path.as_os_str());
    with_machine(workspace, &folder.to_string_lossy())
}

/// The whole path of the folder of a tab.
pub fn path_of(workspace: &LapceWorkspace) -> Option<String> {
    let path = workspace.path.as_ref()?;
    Some(with_machine(workspace, &path.to_string_lossy()))
}

fn with_machine(workspace: &LapceWorkspace, name: &str) -> String {
    match &workspace.kind {
        LapceWorkspaceType::Local => name.to_string(),
        LapceWorkspaceType::RemoteSSH(remote) => format!("{name} [{remote}]"),
        #[cfg(windows)]
        LapceWorkspaceType::RemoteWSL(remote) => format!("{name} [{remote}]"),
    }
}

/// Under the pointer, for the folder at `path`.
fn told(branch: Option<String>, pr: Option<&PrName>, path: &str) -> String {
    let lines = [branch, pr.map(PrName::said), Some(path.to_string())];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

/// The name of a tab, with its branch, the pull request of that and the path of its folder under
/// the pointer.
pub struct TabNameView {
    tab: Rc<WindowTabData>,
    config: ReadSignal<Arc<LapceConfig>>,
}

impl TabNameView {
    pub fn new(
        tab: Rc<WindowTabData>,
        config: ReadSignal<Arc<LapceConfig>>,
    ) -> Self {
        Self { tab, config }
    }
}

impl IntoView for TabNameView {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        let Self { tab, config } = self;
        let name = Label::new(name_of(&tab.workspace))
            .style(|s| s.min_width(0.0).selectable(false).text_ellipsis());
        let Some(path) = path_of(&tab.workspace) else {
            return name.into_any();
        };
        tooltip_label(config, name, move || {
            let branch = tab.branch();
            let branch = branch.map(|name| with_machine(&tab.workspace, &name));
            let pr = tab.pull_request().as_ref().map(PrName::from);
            told(branch, pr.as_ref(), &path)
        })
        .into_any()
    }
}

#[cfg(test)]
mod tests {
    use super::{name_of, told};
    use crate::{
        title_name::{PrName, PrState},
        workspace::{LapceWorkspace, LapceWorkspaceType, SshHost},
    };

    #[test]
    fn a_tab_has_the_name_of_its_folder_and_of_its_machine() {
        let name = |kind, path: Option<&str>| {
            name_of(&LapceWorkspace {
                kind,
                path: path.map(Into::into),
                last_open: 0,
            })
        };
        let local = || LapceWorkspaceType::Local;
        let host = SshHost::from_string("me@host");
        assert_eq!(name(local(), Some("/work/lapce")), "lapce");
        assert_eq!(name(local(), Some("/")), "/");
        assert_eq!(name(local(), None), "New Tab");
        let remote = LapceWorkspaceType::RemoteSSH(host);
        assert_eq!(name(remote, Some("/work/lapce")), "lapce [me@host]");
    }

    #[test]
    fn the_branch_and_its_pull_request_are_over_the_path_under_the_pointer() {
        let told = |branch: Option<&str>, pr: Option<&PrName>| {
            told(branch.map(str::to_string), pr, "/work/lapce")
        };
        assert_eq!(told(Some("a/long/name"), None), "a/long/name\n/work/lapce");
        assert_eq!(told(None, None), "/work/lapce");
        let pr = PrName {
            number: 12,
            state: PrState::Merged,
            title: "Mend it".to_string(),
        };
        assert_eq!(
            told(Some("fix"), Some(&pr)),
            "fix\n#12, merged: Mend it\n/work/lapce"
        );
    }
}
