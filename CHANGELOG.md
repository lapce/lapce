# Changelog

## Unreleased

### Features/Changes
- A Review panel lists the files that differ from a branch, a tag or the last commit, whether committed or not, and opens each beside its old text, in each folder first its folders and then its files. "Review: Next File" and "Review: Previous File" go through them, and so do the arrow keys in the panel. Enter or a double click there goes into the text. Unless a base is chosen it is the branch that the work was made of, as the one below in a stack, from where the work began. Of merged work it is what is not committed
- The Review panel has the files under their folders, or each by itself, by the button beside the base and the command "Review: Toggle Tree". Left and Right, or H and L, close and open a folder, Space marks all files in it or takes their marks off, and a closed one shows what they come to: their comments, their lines and how far they are reviewed. Which folders are closed is remembered for each branch
- The button "Review Changes" beside Run and Debug, and Ctrl+Alt+R (Cmd+Option+R on macOS), turn review on and off. While it is on, files are read only: a command that would edit says so under the caret, and nothing is formatted on save
- While review is on, a letter moves as in vim's normal mode, without modal editing too: h j k l, w, b, gg, G, / and the rest, and v to select. With Ctrl, Alt or Cmd every key stays as it is. Shift+J and Shift+K, or ] c and [ c, go to the next and the previous change and on into the next file, and Tab to the other side of a difference
- Next and Previous Change stop at each function and type of a new file, and of any other run of changed lines, where the syntax of its language is there. The comment and the attributes right above one belong to it
- While review is on, a file that differs from the base is shown as its difference with it, from wherever it is opened. Open files turn in their tabs, on the same line, and are files again once review is off
- A difference is shown side by side, unified in one column, or as the full file with its changes marked, by the switch at the right of its path, "Diff: Side by Side", "Diff: Unified" and "Diff: Full File", or S while review is on. The caret stays on its line. One column is read only and has a button to open the file. A new or a deleted file has one column
- While review is on, R marks a change as reviewed once all its lines were in view, and goes to the next one that is not, through all of its file first and then through the others. Shift+R marks what has changed in the function at the caret, and the boxes beside the changes and at the path of a file mark those. U or Ctrl+Z (Cmd+Z on macOS) takes back the last mark or deleted comment. A line that is written anew is open again
- The Review panel shows which files are reviewed, in full or in part, and how many are. Space there marks the file that the keys are at or takes its marks off, and so does the menu of a row. The box above the list and the command "Mark All as Reviewed" mark all files. U and Ctrl+Z (Cmd+Z on macOS) take that back there too, and bring back marks that were taken off. Tab goes from the base to that box, to the comments and to the files
- "Send Comments", Shift+P while review is on and the button in the Review panel, pastes the comments that are new or changed into a terminal of Lapce in which an agent runs, without Enter, and goes there. Ctrl+` leads back and leaves the terminal open. It asks for the terminal the first time and stays with it for that branch. A shell, tmux or ssh gets none: the comments are copied then, and a line says why. Not on Windows
- While review is on, C writes a comment on the line of the caret or on the selected lines, and so do the button at the end of a line, its menu and the command "Comment". It stands under its line, in every view and in the difference that Source Control opens, goes along with the line and shows the old text of one that has changed. Escape ends it. Comments are kept on this computer for each branch
- The Review panel lists the comments over the files, with what became of the line of each. "Copy Comments", Shift+Y while review is on, puts those that are new or changed on the clipboard as text for an agent, "Copy All Comments" all of them. Shift+C goes to the next comment through all files, and so does the number of comments beside a file in the panel
- A panel "Branches and Pull Requests" lists the branches and the worktrees of the repository that have changes, the newest first, each with the branch that it stands on, its time and its lines, and what is merged under a row of its own. Enter or a click opens a worktree in a window tab of its own with review on, or goes to the tab that has it, in any window. The menu of a row opens it in a new window. A field at its top searches by title, branch, number and author, through the pull requests of others too. A dot stands in a row whose lines have changed since one looked, and a box with a tick in one whose lines are all reviewed. Space sets that box or takes it off, and `u` takes back the last Space. It goes on beside another app while its window can be seen
- Where `gh`, GitHub's own command, is signed in, the rows of that panel have the pull request of each branch: its number, its title and what came of its checks. Your own ones without a branch here, those you are asked to review and those you have reviewed have a row too while they are open. Enter or a click on one without a branch here asks whether to make a worktree for it: its branch is fetched, and `git pull` there gets what is new. The menu of each views it on GitHub. A branch with a pull request stands on the base of that, in the list and in a review that is opened after it is known
- The other open pull requests of the repository are under a row of their own in that panel, closed at first, and are asked for as they are scrolled to. Where `gh` is missing, too old or not signed in, or GitHub is not reached, a line over the list says so. Its button, as the command "Sign In to GitHub", signs in with `gh` in a terminal, on the machine of the folder, and its cross closes the line for the repository
- Enter or a click on a branch without a worktree in that panel asks whether to make one, has git make it and opens it. Its folder is in `<repository>.worktrees` beside the repository, or where the setting `core.worktrees-folder` says
- "Clean Up...", in that panel and as a command, deletes merged branches and their worktrees from the clone, and nothing at GitHub. Each has a box, and what stands against it. One that has files not committed, commits that are nowhere else, unsaved text or a program that runs in its folder cannot be ticked. A file that git ignores, as `.env`, goes to the trash, and build files go for good. Undo brings the branches and the worktrees back, without build files, until its line is closed or for 30 days
- Add file type detection for jinja2 (syntax highlighting added previously)
- Add file type detection and syntax highlighting for Verilog, SystemVerilog and VHDL
- Files of some fifty more languages have their syntax highlighting, indentation and comments by their names, as `.scala`, `.gradle`, `.graphql`, `.f90`, `.nu`, `.typ`, `.gleam`, `.ron`, `.ini`, `Makefile`, `go.mod`, `meson.build` and Git's commit messages. The language had to be picked by hand. `CMakeLists.txt` is no longer plain text
- `.fs` is F#. It was GLSL, which keeps `.fsh`, `.fshader` and `.frag`
- Added document highlight for LSPs which support this feature
- (Un)confirmed state of the editor is properly (re)stored
- Implemented Folder/File choosing in remotes
- The file explorer can now be focused with the mouse, and has keybinds for renaming/deleting files
- A shortcut can be recorded and saved without the mouse: Escape twice ends the recording and goes to Save, which Enter presses. A single Escape is recorded as before
- Moving a file to the trash closes its tabs, except where they have unsaved text
- A window tab has the name of the branch that is checked out in its folder, and the folder's name beside it where two would read the same. Without a branch it has the folder's name as before. The whole branch and the path show under the pointer, and a screen reader has the tabs by name
- The box in the title has the branch's pull request, where it has one: its number, whole at any width, behind a sign of its state. Its title and its state in a word are under the pointer there and on a window tab. It is the one that GitHub told of last, and `gh` is not started for it
- Text on macOS is as thick as in other apps
- A scroll bar's handle lights up in the theme's text colour under the pointer and while dragged
- Lapce runs on floem 0.3
- Cmd+Q quits Lapce on macOS, from wherever the focus is while a window is open
- The menu bar on macOS has New Window, Open Folder and Quit while no window is open
- Files and folders open in the Lapce that runs from the Finder on macOS, from "Open With", from the Dock's icon and by `open -a`. It said that it can't open them ([#578](https://github.com/lapce/lapce/issues/578))
- Fix a file with an accent in its name opening a second time from the file dialogs on macOS, and a new file saved there getting its accents apart from their letters
- A local file that is opened from outside goes to a window with a local folder, or to a new one, and not to one that shows a folder over SSH
- Quit asks once about the unsaved text of all windows and can save it all. What is not saved is there at the next start
- Escape closes a question, as Cancel does
- A window without a folder keeps its unsaved text, untitled files too, for the next such window: over a restart, and where a folder is opened in it. The text was lost
- A window that is closed while others are open keeps its unsaved text: it is there when its folder is opened again, or in the next window without a folder. It was lost without a question
- A folder that is open in several tabs or windows, of one Lapce or of two, keeps the unsaved text of each for the next start. Only that of one was kept. Of two texts of one file the later has the file, and the other comes as an untitled "a.rs (2)". An older Lapce does not see the texts that this one keeps
- Unsaved text of the last session is no more lost when its tab is closed before the file is read, or when the file can't be read any more: Save asks for another place then
- Letters that an input method composes are part of the text when Lapce is quit, a file is saved or its tab is closed. They were lost
- Unsaved text and the commit message are kept while they are typed: one to two seconds after the last letter, and every ten where the typing goes on. After a crash all but that is there again
- If unsaved text can't be kept for the next start, as on a full disk, Quit says so and Lapce stays open
- The mouse wheel glides, and a step of it goes as far as in a browser: 120 pixels on Linux, 100 on Windows, where the system's setting counts, and on macOS about twice as far as before. With Shift it goes sideways
- A swipe stays in the list or editor it began over, and near an axis on that axis. On Wayland the text goes on after a swipe on a touchpad
- The wheel over the line numbers and over the hidden lines of a diff scrolls as over the text
- A selection by the mouse in a terminal shows while it is dragged and scrolls the terminal at its edges. Three clicks select a line, and a key ends the selection
- The wheel scrolls a program that fills the terminal, as `less` and `man`. It did nothing there
- The caret goes over the hidden lines of a diff in one step, and a jump or a find into them shows them. A diff opens with the caret on its first difference, and has a row for the empty line after a file's last line break
- Typing in a large diff and changing its width are several times quicker
- A large diff opens faster
- Typing in a file with thousands of errors and warnings is quicker
- Typing and scrolling in a large file are quicker: the brackets around the caret are looked for once for each place of it, and within 100,000 bytes where a file has no highlighting
- Typing after thousands of edits without a save is quicker
- Side by side, only the side with the keyboard focus highlights its current line
- "Go to Next Difference" and "Go to Previous Difference" work again, in a diff
- When Lapce hits an internal error (a panic), it writes a `crash-*.log` file with a backtrace to its logs folder and shows a notice with the file's path

### Bug Fixes

- Quitting from the Dock on macOS keeps every window and its unsaved text for the next start. All windows but the last were lost
- Fix a second icon of Lapce in the Dock on macOS, now and then, beside the one it was started from
- On macOS a window that Lapce takes out of the Dock, as to ask about its unsaved text, comes to the front and has the keys. It stayed behind the app that was in front
- Closing a diff asks whether to save unsaved text that no other tab has, of either side, as closing a file does. The text was lost. A diff keeps it over a restart too, and a tab in italics that has such text does not give way to the next file
- A diff is where it was after a restart: its caret, the side that has it, its first line and how far it is scrolled sideways. A split of a diff that is scrolled sideways shows both sides there
- A click on the first rows of a diff puts the caret there. In a file with functions or classes it went to the line of the one around
- Typing in a commit message of thousands of lines is as quick as in a short one, and undo after a commit no longer brings the message back
- New File, Open Settings and Open Keyboard Shortcuts give the keys to what they open. A terminal or a panel that had them kept them
- Cut, Copy, Paste, Undo and Redo of the window's Edit menu act on the field or terminal that has the focus, and no longer on the file behind it
- Hide Lapce, Hide Others and Show All in the menu bar on macOS do so, Cmd+H and Cmd+Option+H too. They did nothing. An entry is left out while the keymap gives its key to a command
- Cmd+C, Cmd+V, Cmd+X, Cmd+A and Cmd+Z work in the file dialogs on macOS
- Tab in the settings scrolls to the setting it goes to. It went out of sight
- A commit message that is typed is there again after a restart, until its commit is made. So are the letters that an input method still composes in it
- Tab goes from the commit message to Commit, which Enter and Space press, and on to the files' ticks, where Space sets one
- Tab goes from the open list of a setting on to the next setting, and Shift+Tab back to its box
- An entry of a list in the Settings, as of the colour theme, can be picked again, by a click and by the keys: Up, Down, Home and End mark one, Enter picks it and Escape closes the list. The list opens at the current entry
- Tab goes from the fields of the find bar and the Search panel on to their switches and buttons, which Enter and Space press, and to the results of the panel, where Up, Down and Enter go through them. From the replace field it no longer goes back to the find field, which Shift+Tab does
- The Settings show the current place of a tab's close button, and not another one
- A search of the Settings shows the title of a group only where a setting of it matches, and the file explorer of a window without a folder has no row without a name
- Fix the code in a hover box being in two fonts where only parts of it have a colour
- Fix a letter typed over selections that touch leaving a single caret, and a closing bracket typed over a selection not taking its place
- Fix a list going back to a row that was cut off when it is scrolled right after a click on that row
- With a Chinese input method on macOS the shortcuts on sign keys work, as Cmd+\\ and Ctrl+\`. Its layout gives those keys Chinese signs, also with Cmd held
- With an input method, its list of candidates is right below the line on macOS, and not 600 pixels further down or in the window's corner
- An input method is off where there is nothing to type into, as in the file explorer or a list of the settings. It stayed on there after an editor or the palette
- Fix a commit taking files that are unticked in Source Control, where a change of theirs was staged. They stay staged
- A merge is committed as one, with both its parents. One that has put changes aside, by `--autostash`, is left to git
- A picked commit keeps its author when it is committed from Lapce
- Fix a commit failing where a staged file was deleted on the disk. Source Control had it as deleted and as new or modified
- A file that is edited after it was staged is in Source Control once. Unticked, a new one was committed all the same
- Fix a commit in a sparse checkout deleting the files that are not checked out. They are no longer in the list of changes either
- Fix a crash with "RefCell already borrowed" on typing at the end of a long file whose lines are wrapped
- Fix a crash on splitting an editor at the end of a long file whose lines are wrapped
- Fix the two sides of a diff, its line numbers and its colours coming apart where a line wraps, and its last lines being out of reach
- Fix lines of a diff being hidden again at every edit after they were expanded
- Fix a scroll bar under text that is wrapped to the editor's width
- Fix the last letters of a full line lying under the scroll bar in text that is wrapped to the editor's width
- Fix a double click whose pointer moves a little selecting only a part of the word. A drag from a double click goes on by words, and from a triple click by lines
- Fix the caret being out of sight at every other letter in a commit message higher than its box
- Fix the caret being out of sight in a split that is lower than `cursor-surrounding-lines` asks for
- Fix the scroll bar and the end of a file whose lines are wrapped lagging behind while it is scrolled
- Fix the text going up by a whole line at a step of the wheel or the touchpad where lines above are wrapped and were not shown yet
- Fix a diff that stood far down being blank, or going to other lines, after a change of the font size or the line height
- Fix carets, errors, breakpoints and the view losing their lines when a formatter, a paste or its undo replaces the whole text of a file
- Fix a crash on Windows when a workspace is closed while a plugin still waits for its language server to start
- Fix a terminal whose program is not there stopping its window on Windows: no file could be opened or saved any more. It says why now
- Fix git and other programs that Lapce starts failing now and then with "Broken pipe" after a terminal whose program is not there
- End the plugins, language servers and terminals of a window when it is closed and others stay open
- Fix the shell of a closed terminal staying until Lapce quits, where it had written something that was not read yet
- Fix a terminal that now and then did not open on macOS, with "Device not configured", where another one was closed at the same moment
- A paste of an empty text no longer stops a terminal from taking keys
- The arrow keys, Home and End work in a terminal's program that asks for its own form of them, as `less` does
- An input method, such as Pinyin, types into a terminal. What it composed was lost, and with it every letter typed while it was on. It shows at the caret, and the candidates beside it
- Letters beyond ASCII can be typed and pasted in a terminal on a Mac that is set to English and a region of another language, such as Sweden. They were lost, and in bash a pasted one could run a command from the text
- An input method's candidates open beside the palette's field while it is empty, not over it, and with vim's keys or in review it stays on there while a line or a symbol is previewed
- Cmd and a click open a file named in a terminal on macOS, as in the editor. It was Ctrl
- A selection in a terminal is drawn to the end of its lines, over colours too, and right where it began above the first row
- Fix a crash on closing all tabs of a group, or when another program deletes an open file, with a tab other than the first active
- Fix a crash on moving a diff's tab to another split or splitting a diff in two directions, and a closed diff keeping the old text of its file in memory
- Fix a crash, or another tab being moved, when a tab closed while dragged is dropped. Clicks into the editor went nowhere after that
- Fix a workspace tab staying in its place at every other try to drag it beside another
- Closing a tab that is not in front leaves the one that is, with its focus, caret and place. The closed one's neighbour came to the front. "Close Other Tabs" brings the tab that stays to the front
- A right click on a tab opens its menu and leaves the tab in front where it is. The menu is for the tab that was clicked
- "Close Tabs to the Right" leaves the tabs to the left. It closed all of them but the first
- Fix a hairline between boxes that touch
- Fix Source Control not following a change of `.git/info/exclude` when a folder inside the repository is open
- Fix incorrect syntax property lookup for Fish, Fluent, Forth, Fortran and F#
- C# files, Kotlin build scripts (`.kts`), OCaml interfaces (`.mli`) and `.gitconfig` have their syntax highlighting. So do Nushell, Go templates, Git's commit messages, rebase lists and attributes, LLVM MIR and WebAssembly text where the language is picked by hand
- Toggle Line Comment puts the end of the comment too where the language needs one, as in HTML, CSS, Handlebars, Jinja and OCaml. It wrote the start alone, and the rest of the file was a comment. In C#, Elm and XML it wrote another language's sign, and in some fifty languages, as Scala, F#, Makefiles, Markdown, Verilog and VHDL, it did nothing
- Fix Run and Debug opening `run.toml` in place of its list, and a restarted run using its old configuration, while `run.toml` is still loading
- Fix a preview going to the place of the file shown before it
- Fix a file that is open going back to the place it had when it was last closed, when it is opened again from the explorer or the palette
- Close the hover box when its file is closed or another tab comes to the front
- Fix Discard Changes on a file such as `[id].txt` also throwing away the changes of `i.txt`: its name was taken as a pattern
- Fix Discard Changes on a deleted file taking what is now in its place, such as a folder of its name with new files: Lapce says what is in the way
- A file can be unticked in Source Control by a click again, to leave it out of a commit. The click opened its diff
- A click on the arrow of a file in the Problems panel folds its problems, as one on its name does. The lines of its related places are counted from 1
- A click beside a line number sets a breakpoint again and takes it away, also below the hidden lines of a diff, and a click on a code lens there lists its commands. A breakpoint out of view has no mark at the first line
- `Toggle Breakpoint` in the palette sets a breakpoint at the caret's line, or takes it away. It did nothing
- A click in the text beside the find bar goes to the text, and one on a tab close to the split icons shows the tab
- Show a message when git refuses a commit, a checkout or a discard, or leaves the change, with the file's name and git's reason. A refused commit keeps its message in the field, and undo brings back that of one that was made
- Fix Open Remote File Url, which opened the line above the caret's. It opens all the lines of a selection
- Fix the palette showing commands where it had files, and opening a file where a command was shown, when a letter was typed right after its ":" was deleted, or showing files in a palette that was opened right after Go to File
- Fix commands of the palette that did nothing: Previous Error in Workspace, Go To Symbol In Workspace, Toggle Inlay Hints, Copy Remote File Url and Discard File Changes. Discard Workspace Changes and Install current theme file, which did nothing either, are gone
- Tell a file that is renamed and edited as one change in Source Control, and compare a renamed file with its old one: it was shown as all new
- Fix a renamed file in Source Control and the explorer: it goes by its new name and tells the old one, and Discard Changes takes it back to the old name. It did nothing, or put another file in the trash that had come to the old path
- Fix Source Control with a folder open that is inside a repository: files were listed under wrong paths, Discard Changes could put another file in the trash, and an editor's change marks could compare with another file. Its list now also follows what is saved and discarded above the folder, and commits and branches made in a terminal
- Fix the old side of a diff that looked like an empty file, with every line as new, when git could not read the file's old text: it says so now
- Fix `git gc` in a terminal failing now and then on Windows with "Permission denied" while Lapce reads the repository
- Fix an open diff of Source Control that compared with the commit before the last after a commit, and an editor's change marks that did after a commit of a part of its changes
- Copy Remote File Url works on a branch without an upstream, and on the old side of a diff it links to the commit that is shown
- The status bar shows the line, the column and the language on the old side of a diff too
- Fix a rename that missed files that were not open, or froze Lapce, with `show-tab` off
- Fix a rename or a code action over several files leaving another file in front, and the caret elsewhere: you stay where you were
- Fix an open file read half written when another program empties it before writing it
- Fix a save that rust-analyzer was not told of, so that it never ran `cargo check` after one
- An open file that another program changes is told to language servers as saved, so that the errors of `cargo check` are renewed
- Fix an open file that never takes another program's changes when it was opened through a linked folder or a link
- Fix a change by another program that went unseen on macOS when it was written just as Lapce opened a file: in open files, the explorer, the changes of Git and a review
- Fix a crash that lost unsaved text after another program deleted an open file: its tabs now stay with their text, marked as deleted, and a save writes the file again
- Fix a plugin that exits taking Lapce with it on Windows, unsaved text and all. One that exits or panics now ends alone, on every system, and the language servers it has started run on
- Fix an update of a plugin that fails and leaves the plugin stopped, with its folder empty or half written: the old version runs on until the new one is whole. A plugin that is off stays off when it is updated
- Fix a plugin whose uninstall failed during its update staying at "Installing": it says that the update has ended too
- "Restart to update" asks about unsaved text, as quitting does, once nobody has typed for a second. It ended Lapce without a word, and the text of a window that no session keeps was lost
- An update that fails says why, and leaves the Lapce that runs as it is. On macOS it deleted Lapce.app before it copied the new one. The new version is tried before it is put in place
- After an update Lapce comes back with its `--profile-dir`, `--offline`, `--disable-plugins` and `--plugin-path`
- The packages for Fedora offer no update, which the system's package manager brings
- An update is checked before it is taken: its size and checksum are those that GitHub gives, and on macOS it is signed as the Lapce that it replaces
- An update to a nightly gets the one that is there now. It could take the files of a later one under the version of the first
- Show a message, with the reason, when a plugin stops, does not start or cannot be downloaded. Its button in the list no longer says "Installing" after a failed download, or after an install and an uninstall
- Show a message, with the program and the reason, when a language server that a plugin starts can't be started. The plugin is told as well: it waited for good, and so did one that was turned off, reloaded or updated while its server started
- Show a message when a file can't be saved
- Fix errors, inlay hints, code lenses, semantic colours, symbols and progress that stayed after the language server that gave them had ended or its plugin was turned off
- Fix errors of one language server that vanished when another told of the same file
- Fix a crash, or a message closed that nobody had read, on closing messages with quick clicks on their X
- Fix the terminal panel growing to its full height, or back, on two quick clicks on its + or on a tab's X
- Fix a save writing over what another program or window had written to the file: Lapce now marks a file that has changed on disk and asks before it overwrites it
- Fix every save deleting a file of the same name with `.bak` after it; a save that breaks off half way now says where it keeps the text that was there
- Fix a renamed open file whose saves were lost or that did not take another program's changes: it is now the same open file under its new name, with its breakpoints, problems and places to go back to
- Fix Go Back and Go Forward leading to other lines after lines came in or went above them
- Tell language servers of a renamed file
- Fix every language server being sent the changes to files of every language: each hears of its own now
- Fix a word typed before its language server was ready having no completion: the server is asked once it is there
- Ctrl+Space, or Cmd+I on macOS and Ctrl+I elsewhere, asks for completions at the caret, also where no word is. The keys were bound and did nothing
- Fix what waits for a language server going on for ever when the server dies, and the errors that a plugin reported itself staying after it has stopped
- Fix a language server that now and then did not start on macOS, without a word, where a terminal or another server started at the same moment. The file had no completion, errors or hover till that one ended
- Fix the same wait on macOS for every other program that Lapce runs for its answer: `ssh` and `scp` as a remote folder opens, the shell that gives the environment, and what a plugin runs
- Fix a plugin that waited for ever for its language server, where that had started before the plugin itself was taken in
- Fix a file open in two splits losing the caret of one of them on a restart
- Fix the tab of an untitled file standing in italics after a restart, as a preview does that the next file takes the place of, though something was typed in it. After a crash so did that of any file that was typed in just before
- Fix a tab that was not looked at between two restarts opening at the top of its file, with the caret out of sight
- The strip of tabs is scrolled to the tab of a file that opens, and to the tab in front after a restart. With more tabs than fit it stayed where it was
- Fix the file in front opening at its caret after a restart, and not at the lines that were in view. A file whose lines wrap did so behind another too, and when it was closed and opened again
- A window that was opened by New Window and never moved is where it was at the next start, and one opened from it is beside it. Both went to the corner of the screen
- Fix a folder having two sessions, one for its path with "/" at the end and one without
- Fix a view that jumped to its caret on a save, on an edit in another split and on a change by another program: it goes to the caret only when that has moved in the view itself
- Fix an editor or a diff that showed other lines after a split, after its tab was moved or came back to the front, at another width, or after lines came in above by another split or another program: the first line in view stays the first
- Fix an editor that is scrolled sideways, and is not at its top, beginning at the left end in a split, in the tab beside it, and when its file is opened again
- Fix a diff's split showing its hidden lines as they were at first, and with the right side in front
- Fix a diff left open whose old side could be empty after a restart
- Fix a freeze after typing into a file before its text was there, as with a large file or a remote workspace
- Fix wrapped text in view moving by some lines, now and then, on a change of the text above it
- Fix a jump in a file with long wrapped lines leaving the caret out of view, as to a line, a find result or a definition
- Fix the light bulb standing at another row than the caret's, or out of view, below lines that are wrapped
- Fix Vim's line commands, such as `dd`, taking lines out of a read-only file's view
- Fix the caret staying at its old place when Vim's `<` and `>` move its line, which could crash Lapce at the next letter
- Fix a breakpoint going to the new line when one is put in right above its own
- Fix Disable For Workspace being forgotten at a restart, with the plugins disabled everywhere taken as the workspace's own
- Fix crash on Save All after closing settings (<https://github.com/lapce/lapce/issues/3867>)
- Fix a crash that lost all unsaved text, or wrong colours, on an undo that brings back lines around one deleted before, in a file with colours, and on replacing selections that touch each other
- Fix a crash on opening the theme colour settings, and on closing, renaming or deleting a file after they were open
- Fix a crash on typing after another program made an open file shorter, and keep the caret, selections and snippet placeholders of every editor on a file in place as its text changes
- Fix a crash that lost all unsaved text, on typing quickly into a file with colours that has letters beyond ASCII, such as `→` or `字`
- The colours of a file keep up with quick typing. They stood still until it stopped, in long files at any speed
- Fix memory that each letter typed took for as long as its file was open, where no language server answers
- Lapce goes on after a panic in one of its background jobs, such as a find or the colours of a file, and says so. It ended
- Start without `stderr.log` and `stdout.log` when they cannot be opened, and name a plugin that does not fit in the log instead of panicking
- Fix typed letters showing late in the find field, the palette and other inputs
- Fix an inline completion taken right after typing on: the letters typed since stood behind it a second time. One that comes for an older text is no longer shown, and one that is shown goes along with its text, or away with it. Alt+] and Alt+[ show the next and the previous one, and Tab takes only what is shown
- Close the completion list when an edit by another program or in another place moves the word it is for: what an item adds elsewhere, such as an import, went to a wrong place
- Fix a crash on typing with the completion lens on and letters beyond ASCII
- Fix a crash that lost all unsaved text, on Toggle Comment over lines that are indented with letters beyond ASCII, such as a no-break or an ideographic space
- Fix the jump to a matching or an enclosing bracket going to a wrong place right after an edit, and the same for the indent of a closing bracket. In a file without colours the jump to the closing one that encloses the caret stopped behind it
- Fix the text of a question or a message running out of its box: it wraps, and a long name or path is broken
- Fix a diff that stops before its end after its hidden lines are shown, or does not scroll at all
- Fix an editor near its end scrolling up when its window gets higher
- Fix the two sides of a diff standing rows apart after a jump to a hidden line above them
- Fix a diff that is scrolled sideways moving two pixels to the left with each turn of the wheel up or down, and its two sides standing a pixel apart
- Fix errors that the status line counted but that had no mark and were not in the Problems panel, such as Rust's syntax errors
- Fix the global search building every file it found, not only those in view (<https://github.com/lapce/lapce/issues/4044>)
- Fix a crash on a search for whole words, on a search for a regular expression that can match nothing, and on the on-screen find, in a text with letters beyond ASCII
- Fix Next, Previous and Replace that never end with a regular expression that can match nothing, and "^" found at each letter that repeats the first
- Fix Replace All and the marks of a search going by the text before the last edit
- Enter in the replace field replaces a match and goes to the next. It did nothing. The command is "Replace Next", `replace_next` in the keymaps
- Fix Replace Next leaving out the match that the caret is at
- Fix Enter in the field of the Search panel putting a line break into it, and a selection of several lines going into it
- Fix the find bar showing the last search's text while it counts what "Select Next Current" searches for
- Fix the find bar lying under a diff's row of hidden lines, and going out of a pane that is narrower than it
- Cmd+F, or Ctrl+F, in a panel goes to the find bar of the editor in front. A click on a button of the find bar takes the keys from the text, where letters typed after it went
- Cmd+Shift+F, or Ctrl+Shift+F, selects the text of the Search panel's field where the caret is at no word too
- Fix the wrong letters marked in the palette, the completion list and the results of the global search, beside letters beyond ASCII, in long lines, and in the run configurations
- Fix the global search never ending for a regular expression with "$" in the middle of a file
- A regular expression no longer takes the line break for a part of the line, in the find and in the search of the files, unless it names one: "foo$" finds each line that ends so, with Windows line breaks too, and Replace All of "\s" no longer joins lines
- Fix Match Case having no effect on a regular expression until it was typed anew
- Fix Next staying at an emoji of several parts when the find matches each part
- Fix a plugin that was turned off: it starts when it is turned on again, stays off when a file of its language is opened, and can be uninstalled. An uninstall that fails says so
- Fix Uninstall Plugin deleting the source folder of a plugin under development, as did an update of one linked into the plugins folder: only what is in the plugins folder goes
- Fix a line of the search results sitting too high when it is too long for the panel
- Fix the gigabytes of memory taken to compare a file with its last commit, or the two sides of a diff, where tens of thousands of lines had changed
- Fix Lapce's windows having no icon of their own in a Wayland dock. On X11 the window class is `dev.lapce.lapce` now, no longer `lapce`
- Fix a crash, or the terminals being closed, on moving the terminal panel to another side (<https://github.com/lapce/lapce/issues/3338>)
- Fix the tabs without an icon and a close button with "Tab Close Button" at Left
- Fix a click far to the right of a check box in the settings setting it
- Fix Ctrl+W on Linux and Windows not closing the settings and the other tabs without an editor
- Escape ends a `d`, `y`, `<` or `>` that waits for a motion
- Shift, pressed for the second key of a sequence, no longer ends it: `] }` and `[ (` work
- Fix a split terminal starting another shell than the default profile's
- Closing one debug terminal of a split ends its debug session, as closing its tab does
- A worktree of the repository that is in its folder is no longer listed as a new file in Source Control or as a new repository in Review

## 0.4.6

### Features/Changes

- Add `.har` file extension as recognised JSON language (<https://github.com/lapce/lapce/pull/3853>)
- Remove builds for Ubuntu Oracular, add Ubuntu Plucky (<https://github.com/lapce/lapce/pull/3808>)

### Bug Fixes

- Fix mouse wheel scrolling when viewing diff (<https://github.com/lapce/lapce/issues/3821>)
- Fix editor tabs not selectable while appearing selectable (<https://github.com/lapce/lapce/pull/3818>)
- Fix flickering when reordering editor tabs (<https://github.com/lapce/lapce/pull/3818>)
- Fix diff viewer to scroll using mouse (<https://github.com/lapce/lapce/issues/3821>)
- Fix updating window scale when it changes via settings tab (<https://github.com/lapce/lapce/issues/3832>)
- Fix vendor tarball not being included in GitHub release
- Fix cursor style inconsistencies (<https://github.com/lapce/lapce/pull/3819>)

## 0.4.5

### Bug Fixes

- Fix missing/incorrect metadata for Linux packages using AppStream metainfo
- Fix incorrect version in macOS/Windows package metadata
- Fix rendering issues when using custom scale display (<https://github.com/lapce/lapce/issues/3795>)

## 0.4.4

### Features/Changes

- Update Fedora releases to use 41/42
- Update Alpine to latest (used for building portable lapce-proxy)
- Remove Ubuntu Focal (20.04)

### Bug Fixes

- Fix dropdown menu disappearing after releasing mouse button (<https://github.com/lapce/lapce/issues/3786>)
- Fix issue with cargo vendoring due to duplicate `dpi` crate

## 0.4.3

### Features/Changes

- Add Ubuntu 24.04 LTS (noble) build
- Use Diff syntax for files with .diff/.patch extensions by default.
- Update titles of file dialogs for better clarity
- Bump to Rust 2024 Edition
- Implement "Find References" panel
- Implement "Go To Implementation" panel

### Bug Fixes

- Fix pointer event not working on plugin panel
- Fix rename/new file editor in file explorer is too small

## 0.4.2

### Features/Changes

- Implement "Run in terminal"
- Implement document symbols in a panel
- Implement "Go To Location" functionality in the Diff editor.
- Implement on screen find which is similar to `f` in vim but for the whole screen.
- Make file explorer horizontal scrollable
- Implement "Reveal in system file explorer"

### Bug Fixes

- Fix markdown syntax highlighting
- Fix click issue on window error message

## 0.4.1

### Features/Changes

- Add fedora builds
- Finish tree sitter dynamic library support by downloading from https://github.com/lapce/tree-sitter-grammars
- Saves scale configuration in settings to restore at startup
- text in ui can be selected and copied
- add right click context menu for editor tab
- terminal: added support for Alt+ some character input
- Terminal: right-click to add "clear all" function
- terminal: double-click to maximize bottom
- initial lsp code lens support for rust-analyzer
- Context menu for "reveal file in explorer"
- support rust-analyzer's notification "experimental/serverStatus"
- jump to definition support in Inlay Hints
- "Show Call Hierarchy" support
- Add proxy support and retry to all HTTPS GET requests.
- Implement the drag-and-drop to open file/folder

### Bug Fixes

- [#3203](https://github.com/lapce/lapce/pull/3203): Fallback to default theme is theme key is not found
- use windows subsystem to prevent console running
- reimplement gotodefinition on cmd/ctrl+click
- fix crash on tinyskia renderer
- show file status for scratch documents
- fix crash due to locale_config

## 0.4.0

### Features/Changes

- [#2723](https://github.com/lapce/lapce/pull/2723): Line wrapping based on width (no column-based yet)
- [#1277](https://github.com/lapce/lapce/pull/1277): Error message prompted on missing git user.email and/or user.name
- [#2910](https://github.com/lapce/lapce/pull/2910): Files can be compared in the diff editor
- [#2918](https://github.com/lapce/lapce/pull/2918): Allow searching the shortcuts overview by shortcut (e.g. "Ctrl+P") or when condition (e.g. "list_focus")
- [#2955](https://github.com/lapce/lapce/pull/2955): Using glob patterns to hide files or directories in explorer
- [#3026](https://github.com/lapce/lapce/pull/3026): Add missing file explorer context menu entries
- [#3047](https://github.com/lapce/lapce/pull/3047): Add support for different CrLf/Lf line endings per-file
- [#3053](https://github.com/lapce/lapce/pull/3053): Add tooltips to various places
- [#3069](https://github.com/lapce/lapce/pull/3069): Allow color variables for themes
- [#3086](https://github.com/lapce/lapce/pull/3086): Add folding to panels
- [#3095](https://github.com/lapce/lapce/pull/3095): Add option to hide the Open Editors section in the explorer
- [#3096](https://github.com/lapce/lapce/pull/3096): Add source control status coloring to file explorer
- [#2989](https://github.com/lapce/lapce/pull/2989): Add building packages for linux distros
- [#3123](https://github.com/lapce/lapce/pull/3123): Swap sled to plain text file for db

### Bug Fixes

- [#2779](https://github.com/lapce/lapce/pull/2779): Fix files detection on fresh git/VCS repository
- [#3031](https://github.com/lapce/lapce/pull/3031): Fix find not receiving inputs when clicked
- [#3142](https://github.com/lapce/lapce/pull/3142): Fix terminal default profile saving incorrectly
- [#3158](https://github.com/lapce/lapce/pull/3158): Fix ShowHover command for showing hover with keybind
- [#3119](https://github.com/lapce/lapce/pull/3119): Fix non US keyboard layout

## 0.3.1

### Features/Changes

### Bug Fixes

- [#2754](https://github.com/lapce/lapce/pull/2754): Don't mark nonexistent files as read only (fix saving new files)
- [#2819](https://github.com/lapce/lapce/issues/2819): `Save Without Formatting` doesn't save the file

## 0.3.0

### Features/Changes

- [#2190](https://github.com/lapce/lapce/pull/2190): Rewrite with Floem UI
- [#2425](https://github.com/lapce/lapce/pull/2425): Reimplement completion lens
- [#2498](https://github.com/lapce/lapce/pull/2498): Show Lapce as an option when doing "Open With..." on Linux
- [#2549](https://github.com/lapce/lapce/pull/2549): Implement multi-line vim-motion yank and delete (`3dd`, `2yy`, etc.)
- [#2553](https://github.com/lapce/lapce/pull/2553): Implement search and replace
- [#1809](https://github.com/lapce/lapce/pull/1809): Implement debug adapter protocol

### Bug Fixes

- [#2650](https://github.com/lapce/lapce/pull/2650): Inform language servers that Lapce supports LSP diagnostics

## 0.2.8

### Features/Changes

- [#1964](https://github.com/lapce/lapce/pull/1964): Add option to open files at line/column
- [#2403](https://github.com/lapce/lapce/pull/2403): Add basic Vim marks feature

### Bug Fixes

## 0.2.7

### Features/Changes

### Bug Fixes

- [#2209](https://github.com/lapce/lapce/pull/2209): Fix macOS crashes
- [#2228](https://github.com/lapce/lapce/pull/2228): Fix `.desktop` entry to properly associate with Lapce on Wayland

## 0.2.6

### Breaking changes

- [#1820](https://github.com/lapce/lapce/pull/1820): Add remote svg icon colour to theme, disable plugin settings when none are available
- [#1988](https://github.com/lapce/lapce/pull/1987): Replace modal status background with background/foreground theme keys

### Features/Changes

- [#1899](https://github.com/lapce/lapce/pull/1899): Improve sorting files with numbers
- [#1831](https://github.com/lapce/lapce/pull/1831): Plugin settings shown on right click
- [#1830](https://github.com/lapce/lapce/pull/1830): Adds Clojure language support
- [#1835](https://github.com/lapce/lapce/pull/1835): Add mouse keybinds
- [#1856](https://github.com/lapce/lapce/pull/1856): Highlight git/VCS modified files in explorer, palette, and buffer tabs
- [#1574](https://github.com/lapce/lapce/pull/1574): Panel sections can be expanded/collapsed
- [#1938](https://github.com/lapce/lapce/pull/1938): Use dropdown for theme selection in settings
- [#1960](https://github.com/lapce/lapce/pull/1960): Add sticky headers and code lens for PHP
- [#1968](https://github.com/lapce/lapce/pull/1968): Completion lens (disabled by default)
  - ![image](https://user-images.githubusercontent.com/13157904/211959283-c3229cfc-28d7-4676-a50d-aec7d47cde9f.png)
- [#1972](https://github.com/lapce/lapce/pull/1972): Add file duplication option in fs tree context menu
- [#1991](https://github.com/lapce/lapce/pull/1991): Implement rendering of images in markdown views
- [#2004](https://github.com/lapce/lapce/pull/2004): Add ToggleHistory command
- [#2033](https://github.com/lapce/lapce/pull/2033): Add setting for double click delay (Currently only works for opening file from the explorer)
- [#2045](https://github.com/lapce/lapce/pull/2045): Add 'Rename Symbol' option on right-click
- [#2071](https://github.com/lapce/lapce/pull/2071): Add command and keybinds to delete line
- [#2073](https://github.com/lapce/lapce/pull/2073): Add Ctrl+{a,e,k} keybinds on macOS
- [#2128](https://github.com/lapce/lapce/pull/2128): Add Lapce app icon to logo collection
- [#2127](https://github.com/lapce/lapce/pull/2127): Extended double-click options with file-only and file + folders mode
- [#1944](https://github.com/lapce/lapce/pull/1944): Add filter input in git branch selection
  - ![image](https://user-images.githubusercontent.com/4404609/211232461-293e3b31-4e17-457e-825c-3018699a6fc2.png)

### Bug Fixes

- [#1911](https://github.com/lapce/lapce/pull/1911): Fix movement on selections with left/right arrow keys
- [#1939](https://github.com/lapce/lapce/pull/1939): Fix saving/editing newly saved-as files
- [#1971](https://github.com/lapce/lapce/pull/1971): Fix up/down movement on first/last line
- [#2036](https://github.com/lapce/lapce/pull/2036): Fix movement on selections with up/down arrow keys
- [#2056](https://github.com/lapce/lapce/pull/2056): Fix default directory of remote session file picker
- [#2072](https://github.com/lapce/lapce/pull/2072): Fix connection issues from Windows to lapce proxy
- [#2069](https://github.com/lapce/lapce/pull/2045): Fix not finding git repositories in parent path
- [#2131](https://github.com/lapce/lapce/pull/2131): Fix overwriting symlink
- [#2188](https://github.com/lapce/lapce/pull/2188): Fix auto closing matching pairs in inappropriate inputs

## 0.2.5

### Breaking changes

- [#1726](https://github.com/lapce/lapce/pull/1726): Add more panel theme keys, apply hover first, then current item colour

### Features/Changes

- [#1791](https://github.com/lapce/lapce/pull/1791): Add highlighting for scope lines
- [#1767](https://github.com/lapce/lapce/pull/1767): Added CMake tree-sitter syntax highlighting
- [#1759](https://github.com/lapce/lapce/pull/1759): Update C tree-sitter and highlight queries
- [#1758](https://github.com/lapce/lapce/pull/1758): Replaced dlang syntax highlighting
- [#1713](https://github.com/lapce/lapce/pull/1713): Add protobuf syntax and highlighting
- [#1720](https://github.com/lapce/lapce/pull/1720): Display signature/parameter information from LSP
- [#1723](https://github.com/lapce/lapce/pull/1723): In the palette, display the keybind for a command adjacent to it
- [#1722](https://github.com/lapce/lapce/pull/1722): Add 'Save without Formatting'; Add option to disable formatting on autosave
- [#1741](https://github.com/lapce/lapce/pull/1741): Add syntax highlighting for glsl
- [#1756](https://github.com/lapce/lapce/pull/1756): Add support for ssh port with `[user@]host[:port]`
- [#1760](https://github.com/lapce/lapce/pull/1760): Add vim motions `cw`, `ce`, `cc`, `S`, and QOL modal bind `gf`
- [#1770](https://github.com/lapce/lapce/pull/1770): Add support for terminal tabs

### Bug Fixes

- [#1771](https://github.com/lapce/lapce/pull/1771): Update tree-sitter-bash
- [#1737](https://github.com/lapce/lapce/pull/1726): Fix an issue that plugins can't be upgraded
- [#1724](https://github.com/lapce/lapce/pull/1724): Files and hidden folders no longer will be considered when trying to open a plugin base folder
- [#1753](https://github.com/lapce/lapce/pull/1753): Limit proxy search response size in order to avoid issues with absurdly long lines
- [#1805](https://github.com/lapce/lapce/pull/1805): Fix some LSP bugs causing code actions to not show up correctly

## 0.2.4

### Features/Changes

- [#1700](https://github.com/lapce/lapce/pull/1700): Add prisma syntax and highlighting
- [#1702](https://github.com/lapce/lapce/pull/1702): Improved svelte treesitter queries
- [#1690](https://github.com/lapce/lapce/pull/1690): Add codelens and sticky headers for Dart
- [#1711](https://github.com/lapce/lapce/pull/1711): Add zstd support for plugin
- [#1715](https://github.com/lapce/lapce/pull/1715): Add support for requests from plugins

### Bug Fixes

- [#1710](https://github.com/lapce/lapce/pull/1710): Fix autosave trying to save scratch files
- [#1709](https://github.com/lapce/lapce/pull/1709): Fix search result ordering
- [#1708](https://github.com/lapce/lapce/pull/1708): Fix visual issue when search panel is placed to either side panel

## 0.2.3

### Features/Changes

- [#1655](https://github.com/lapce/lapce/pull/1655): Add status foreground theme key, use author colour for plugin version
- [#1646](https://github.com/lapce/lapce/pull/1646): Fork the process when started from terminal
- [#1653](https://github.com/lapce/lapce/pull/1653): Paint plugin icons
- [#1644](https://github.com/lapce/lapce/pull/1644): Added "Reveal in File Tree" action to the editor tabs context menu
- [#1645](https://github.com/lapce/lapce/pull/1645): Add plugin search

### Bug Fixes

- [#1651](https://github.com/lapce/lapce/pull/1651): Fixed an issue where new windows would never be created after closing all windows on macOS.
- [#1637](https://github.com/lapce/lapce/issues/1637): Fix python using 7 spaces instead of 4 spaces to indent
- [#1669](https://github.com/lapce/lapce/issues/1669): It will now remember panel states when open a new project
- [#1706](https://github.com/lapce/lapce/issues/1706): Fix the issue that color can't be changed in theme settings

## 0.2.2

### Features/Changes

- [#1643](https://github.com/lapce/lapce/pull/1643): Use https://plugins.lapce.dev/ as the plugin registry
- [#1620](https://github.com/lapce/lapce/pull/1620): Added "Show Hover" keybinding that will trigger the hover at the cursor location
- [#1619](https://github.com/lapce/lapce/pull/1619):
  - Add active/inactive tab colours
  - Add primary button colour
  - Add hover effect in source control panel
  - Add colour preview in settings
- [#1617](https://github.com/lapce/lapce/pull/1617): Fixed a stack overflow that would crash lapce when attempting to sort a large number of PaletteItems
- [#1609](https://github.com/lapce/lapce/pull/1609): Add syntax highlighting for erlang
- [#1590](https://github.com/lapce/lapce/pull/1590): Added ability to open file and file diff from source control context menu
- [#1570](https://github.com/lapce/lapce/pull/1570): Added a basic tab context menu with common close actions
- [#1560](https://github.com/lapce/lapce/pull/1560): Added ability to copy active editor remote file path to clipboard
- [#1510](https://github.com/lapce/lapce/pull/1510): Added support to discard changes to a file
- [#1459](https://github.com/lapce/lapce/pull/1459): Implement icon theme system
  - **This is a breaking change for colour themes!**
  - Colour themes should now use `[color-theme]` table format in theme TOML
  - `volt.toml` now use `color-themes` and `icon-themes` keys. `themes` key is not used anymore.
- [#1554](https://github.com/lapce/lapce/pull/1554): Added XML language support
- [#1472](https://github.com/lapce/lapce/pull/1472): Added SQL language support
- [#1531](https://github.com/lapce/lapce/pull/1531): Improved Ctrl+Left command on spaces at the beginning of a line
- [#1491](https://github.com/lapce/lapce/pull/1491): Added Vim shift+c to delete remainder of line
- [#1508](https://github.com/lapce/lapce/pull/1508): Show in progress when Lapce is self updating
- [#1475](https://github.com/lapce/lapce/pull/1475): Add editor setting: "Cursor Surrounding Lines" which sets minimum number of lines above and below cursor
- [#1525](https://github.com/lapce/lapce/pull/1525): Add editor indent guide
- [#1521](https://github.com/lapce/lapce/pull/1521): Show unique paths to disambiguate same file names
- [#1452](https://github.com/lapce/lapce/pull/1452): Wrap selected text with brackets/quotes
- [#1421](https://github.com/lapce/lapce/pull/1421): Add matching bracket highlighting
- [#1541](https://github.com/lapce/lapce/pull/1541): Order palette items according to last execute time

### Bug Fixes

- [#1566](https://github.com/lapce/lapce/pull/1565)|[#1568](https://github.com/lapce/lapce/pull/1568): Use separate colour for drag and drop background
- [#1459](https://github.com/lapce/lapce/pull/1459): Fix opening currently used logfile
- [#1505](https://github.com/lapce/lapce/pull/1505): Fix proxy download for hosts with curl without -Z flag
- [#1483](https://github.com/lapce/lapce/pull/1483): Fix showing the close icon for the first tab when opening multiple tab
- [#1477](https://github.com/lapce/lapce/pull/1477): Now use `esc` to close searchbar regardless of the current focus
- [#1507](https://github.com/lapce/lapce/pull/1507): Fixed a crash when scratch buffer is closed
- [#1547](https://github.com/lapce/lapce/pull/1547): Fix infinite cycle in workspace symbol search
- [#1628](https://github.com/lapce/lapce/pull/1541): Fix kts files not being recognized

## 0.2.1

### Features/Changes

- [#1050](https://github.com/lapce/lapce/pull/1050): Collapse groups of problems in the problem list panel
- [#1165](https://github.com/lapce/lapce/pull/1165): Command to reveal item in system file explorer
- [#1196](https://github.com/lapce/lapce/pull/1196): Always show close button on focused editor tabs
- [#1208](https://github.com/lapce/lapce/pull/1208): Sticky header breadcrumbs
  - This provides a header at the top which tells you information about the current scope! Especially useful for long blocks of code
  - ![image](https://user-images.githubusercontent.com/13157904/195404556-2c329ebb-f721-4d55-aa22-56a54f8e8454.png)
  - As well, you can see that there is now a breadcrumb path to the current file.
  - A language with syntax highlighting can have this added, even without an LSP. Take a look at `language.rs` if your language isn't supported!
- [#1198](https://github.com/lapce/lapce/pull/1198): Focus current theme/language in palette
- [#1244](https://github.com/lapce/lapce/pull/1244); Prettier plugin panel
- [#1238](https://github.com/lapce/lapce/pull/1238): Improved multicursor selection
- [#1291](https://github.com/lapce/lapce/pull/1291): Use link colour for empty editor buttons
- [#1234](https://github.com/lapce/lapce/commit/07390f0c90c0700d1f69409bf48723d15090c474): Automatic line height
- [#1262](https://github.com/lapce/lapce/pull/1262): Add absolute/relative copy path to file explorer
- [#1284](https://github.com/lapce/lapce/pull/1284): Render whitespace (default: none)
  - ![image](https://user-images.githubusercontent.com/13157904/195410868-f27db85f-d7d2-4197-84f0-12d6c44e2053.png)
- [#1308](https://github.com/lapce/lapce/pull/1308): Handle LSP ResourceOp
- [#1251](https://github.com/lapce/lapce/pull/1251): Add vim's paste-before `P` command
- [#1319](https://github.com/lapce/lapce/pull/1319): Add information page for plugins
- [#1344](https://github.com/lapce/lapce/pull/1344): Replace the branch-selector menu with a scrollable list
- [#1352](https://github.com/lapce/lapce/pull/1352): Add duplicate line up/down commands
- [#1281](https://github.com/lapce/lapce/pull/1281): Implement logic for displaying plugin installation status
- [#1353](https://github.com/lapce/lapce/pull/1353): Implement syntax aware selection
- [#1358](https://github.com/lapce/lapce/pull/1358): Add autosave implementation
- [#1381](https://github.com/lapce/lapce/pull/1381): Show multiple hover items in the hover box
- [#1040](https://github.com/lapce/lapce/pull/1040): Add keybindings for `Shift-Del`, `Shift-Ins`, and `Ctrl-Ins`
- [#1401](https://github.com/lapce/lapce/pull/1401): Merge semantic and tree-sitter syntax highlighting
- [#1426](https://github.com/lapce/lapce/pull/1426): Add cursor position/current selection in status bar
  - ![image](https://user-images.githubusercontent.com/13157904/195414557-dbf6cff1-3ab2-49ec-ba9d-c7507b2fc83a.png)
- [#1420](https://github.com/lapce/lapce/pull/1420): Add LSP `codeAction/resolve` support
- [#1440](https://github.com/lapce/lapce/pull/1440): IME support
- [#1449](https://github.com/lapce/lapce/pull/1449): Plugin settings in the editor support. Though this still needs some work from plugins to expose them all nicely!
- [#1441](https://github.com/lapce/lapce/pull/1441): Button for Case-Sensitive search
- [#1471](https://github.com/lapce/lapce/pull/1471): Add command to (un)install Lapce from/to PATH
- [#1419](https://github.com/lapce/lapce/pull/1419): Add atomic soft tabs: now you can move your cursor over four spaces as if it was a single block

### Syntax / Extensions

- [#957](https://github.com/lapce/lapce/pull/957): Replace existing tree-sitter syntax highlighting code with part of Helix's better implementation
  - This means that syntax highlighting for more languages! Such as fixing markdown support, and making so that languages embedded in others (like JavaScript in HTML) work.
  - Note that not all themes have updated themselves to include the extra scopes/colors.
- [#1036](https://github.com/lapce/lapce/pull/1036): Recognize ESM/CJS extensions for JavaScript/TypeScript
- [#1007](https://github.com/lapce/lapce/pull/1007): Add ability to bind a key shortcut for quitting the editor
- [#1104](https://github.com/lapce/lapce/pull/1104): Add syntax highlighting for Dockerfile, C#, and Nix
- [#1118](https://github.com/lapce/lapce/pull/1118): Recognize `pyi, pyc, pyd, pyw` extensions for Python
- [#1122](https://github.com/lapce/lapce/pull/1122): Recognize extensions for DLang
- [#1335](https://github.com/lapce/lapce/pull/1335): Highlighting for DLang
- [#1153](https://github.com/lapce/lapce/pull/1050): Recognize and add highlighting for Dart
- [#1161](https://github.com/lapce/lapce/pull/1161): Recognize and add highlighting for Svelte and LaTeX files
- [#1299](https://github.com/lapce/lapce/pull/1299): Recognize and add highlighting for Kotlin
- [#1326](https://github.com/lapce/lapce/pull/1326): Recognize and add highlighting for Vue
- [#1370](https://github.com/lapce/lapce/pull/1370): Recognize and add highlighting for R
- [#1416](https://github.com/lapce/lapce/pull/1416): Recognize and add highlighting for Scheme
- [#1145](https://github.com/lapce/lapce/pull/1145): Adds/Fixes highlighting for C/C++/TypeScript/JavaScript/Zig/Bash
- [#1272](https://github.com/lapce/lapce/pull/1272): Adds/Fixes highlighting for Elm/JSX/TSX
- [#1450](https://github.com/lapce/lapce/pull/1450): Add `tf` extension for HCL

### Bug Fixes

- [#1030](https://github.com/lapce/lapce/pull/1030): Don't try to open an font file with an empty name if there is no font family set
- [9f0120d](https://github.com/lapce/lapce/commit/9f0120df85e3aaaef7fbb43385bb15d88443260a): Fix excessive CPU usage in part of the code
- [bf5a98a](https://github.com/lapce/lapce/commit/bf5a98a6d432f9d2abdc1737da2d075e204771fb): Fix issue where sometimes Lapce can't open
- [#1084](https://github.com/lapce/lapce/pull/1084): Use host shell in terminal when running inside Flatpak
- [#1120](https://github.com/lapce/lapce/pull/1120): Make Alt+Backspace work in the terminal properly
- [#1127](https://github.com/lapce/lapce/pull/1127): Improve Julia highlighting
- [#1179](https://github.com/lapce/lapce/pull/1179): Various improvements/fixes to window-tab functionality
- [#1210](https://github.com/lapce/lapce/pull/1210): Fixed closing modified file when closing split
- [#1219](https://github.com/lapce/lapce/pull/1219): Fix append command behavior
- [#1250](https://github.com/lapce/lapce/pull/1250): Fix too long socket path for proxy
- [#1252](https://github.com/lapce/lapce/pull/1252): Check whether the active editor tab index actually exists, avoiding a potential crash
- [#1294](https://github.com/lapce/lapce/pull/1294): Backward word deletion should respect whitespace better
- [#1301](https://github.com/lapce/lapce/pull/1301): Fix incorrect path when going from Url -> PathBuf (such as from an LSP)
- [#1368](https://github.com/lapce/lapce/pull/1368): Fix tabstop for postfix completions
- [#1388](https://github.com/lapce/lapce/pull/1388): Fix regex search within the terminal
- [#1423](https://github.com/lapce/lapce/pull/1423): Fix multiple cursor offset after inserting opening pair
- [#1434](https://github.com/lapce/lapce/pull/1434): Join PATH with correct platform separator
- [#1443](https://github.com/lapce/lapce/pull/1443): Correct terminal font sizing
- [#1453](https://github.com/lapce/lapce/pull/1453): Trim whitespace from search results
- [#1461](https://github.com/lapce/lapce/pull/1461): Load shell environment when launching from GUI
- Many more fixes!

### Other

- [#1191](https://github.com/lapce/lapce/pull/1191): Tone down default inlay hint background color in Lapce dark theme
- [#1227](https://github.com/lapce/lapce/pull/1227): Don't restore cursor mode on undo
- [#1413](https://github.com/lapce/lapce/pull/1413): Disable format-on-save by default. Remember to re-enable this if you want it!
- [#1404](https://github.com/lapce/lapce/pull/1404): Log panics with full backtrace as error
