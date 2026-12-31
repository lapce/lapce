//! The last row of a search: how far the pull requests of others were looked through.

use lapce_rpc::github::{GithubError, GithubRepository};
use url::Url;

use super::{RowNote, github_note};
use crate::all_work::{Looked, Others};

/// What its button does.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Help {
    Try,
    /// Has GitHub search this one itself.
    Search(GithubRepository),
}

impl Help {
    pub(super) fn from_looked(looked: &Looked) -> Option<Self> {
        match &looked.failed {
            Some(
                GithubError::NoProgram
                | GithubError::TooOld
                | GithubError::NotSignedIn,
            ) => None,
            Some(GithubError::NotReached | GithubError::Other(_)) => Some(Self::Try),
            None if looked.is_to_ask => None,
            None => looked.rest.clone().map(Self::Search),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Try => "Try Again",
            Self::Search(_) => "Search on GitHub",
        }
    }
}

/// None where all were looked at and some match. Why some were not is left to the line over the list
/// if that `is_told_why`.
pub(super) fn note(
    looked: &Looked,
    others: &Others,
    text: &str,
    has_matches: bool,
    is_told_why: bool,
) -> Option<RowNote> {
    let (known, count) = (others.known, others.count);
    let none = (!has_matches).then(|| format!("No match for \"{}\".", text.trim()));
    let words = match &looked.failed {
        Some(err) => {
            let missing = count.saturating_sub(known);
            let missing = format!("{missing} of {count} by others not searched");
            let why = match err {
                _ if is_told_why => ".".to_string(),
                GithubError::NotSignedIn => ": not signed in to GitHub.".to_string(),
                err => format!(": {}", github_note::why(err)),
            };
            let all = [none, Some(missing + &why)].into_iter().flatten();
            all.collect::<Vec<_>>().join("\n")
        }
        None if looked.is_to_ask => {
            return Some(RowNote::waits(format!(
                "Looking at {known} of {count} by others..."
            )));
        }
        None if looked.rest.is_some() => format!("{known} of {count} searched."),
        None => none?,
    };
    let button = Help::from_looked(looked).map(|help| help.name());
    Some(RowNote::told(words, button))
}

/// The open pull requests of `at` that GitHub finds by `text`.
pub(super) fn search_at_github(at: &GithubRepository, text: &str) -> Option<String> {
    let GithubRepository { host, owner, name } = at;
    let page = format!("https://{host}/{owner}/{name}/pulls");
    let words = format!("is:pr is:open {}", text.trim());
    let page = Url::parse_with_params(&page, [("q", words)]).ok()?;
    Some(page.into())
}

#[cfg(test)]
mod tests {
    use lapce_rpc::github::{GithubError, GithubRepository};

    use super::{Help, note, search_at_github};
    use crate::all_work::{Looked, Others};

    fn repository() -> GithubRepository {
        GithubRepository {
            host: "git.example".to_string(),
            owner: "lapce".to_string(),
            name: "lapce".to_string(),
        }
    }

    #[test]
    fn the_last_row_says_how_far_they_were_looked_through() {
        let of = |looked: &Looked, known, count, has_matches| {
            let others = Others {
                count,
                known,
                more: None,
            };
            let note = note(looked, &others, " zig ", has_matches, false)?;
            assert!(!note.is_dim, "it is read as a line of the list");
            Some((note.text, note.button))
        };
        let says = |text: &str, button| Some((text.to_string(), button));
        let all = Looked::default();
        assert_eq!(of(&all, 77, 77, true), None);
        assert_eq!(of(&all, 77, 77, false), says("No match for \"zig\".", None));

        let asks = Looked {
            is_to_ask: true,
            rest: Some(repository()),
            ..Looked::default()
        };
        for has_matches in [true, false] {
            let now = of(&asks, 60, 77, has_matches);
            assert_eq!(now, says("Looking at 60 of 77 by others...", None));
        }

        let at_end = Looked {
            rest: Some(repository()),
            ..Looked::default()
        };
        let button = Some("Search on GitHub");
        for has_matches in [true, false] {
            let now = of(&at_end, 300, 4812, has_matches);
            assert_eq!(now, says("300 of 4812 searched.", button));
        }

        let failed = |err| Looked {
            is_to_ask: true,
            failed: Some(err),
            ..Looked::default()
        };
        let again = Some("Try Again");
        let not_reached = failed(GithubError::NotReached);
        assert_eq!(
            of(&not_reached, 30, 77, true),
            says(
                "47 of 77 by others not searched: GitHub can't be reached.",
                again,
            ),
        );
        assert_eq!(
            of(&not_reached, 30, 77, false),
            says(
                "No match for \"zig\".\n47 of 77 by others not searched: \
                 GitHub can't be reached.",
                again,
            ),
        );
        assert_eq!(
            of(&failed(GithubError::Other("Go slow.".into())), 30, 77, true),
            says("47 of 77 by others not searched: Go slow.", again),
        );
        for (err, why) in [
            (GithubError::NotSignedIn, "not signed in to GitHub."),
            (GithubError::NoProgram, "gh is not installed."),
            (GithubError::TooOld, "gh is too old."),
        ] {
            let text = format!("47 of 77 by others not searched: {why}");
            assert_eq!(of(&failed(err), 30, 77, true), says(&text, None));
        }
        let others = Others {
            count: 77,
            known: 30,
            more: None,
        };
        let told = note(&not_reached, &others, "zig", true, true).unwrap();
        assert_eq!(told.text, "47 of 77 by others not searched.");
    }

    #[test]
    fn github_searches_for_the_words_as_an_address_has_them() {
        let page = |text| search_at_github(&repository(), text).unwrap();
        assert_eq!(
            page(" tab #41&x=ö+ "),
            "https://git.example/lapce/lapce/pulls\
             ?q=is%3Apr+is%3Aopen+tab+%2341%26x%3D%C3%B6%2B",
        );
        let at_end = Looked {
            rest: Some(repository()),
            ..Looked::default()
        };
        assert_eq!(Help::from_looked(&at_end), Some(Help::Search(repository())));
    }
}
