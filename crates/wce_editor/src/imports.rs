//! Asset import in the editor: the commands `import`, `reimport`, `delete_import` and `imports` over `wce_import`. The work goes on a
//! thread; a script waits for it at its line, otherwise the status bar and the log say how it ended.

use std::path::PathBuf;
use std::thread::JoinHandle;

use wce_editor_core::command_registry::{CommandRegistry, CommandResult};
use wce_foundation::log;
use wce_import::{Batch, Choices, Level, Outcome, Project, Refused, delete, find, import, list, look, reimport};

use crate::editor::Editor;

type Done = (Vec<Outcome>, Vec<Refused>);

#[derive(Default)]
pub(crate) struct Imports {
    job: Option<Job>,
}

struct Job {
    worker: JoinHandle<Done>,

    /// The script line that waits for it.
    asked: Option<(String, Vec<String>)>,
}

impl Imports {
    /// Quitting waits for it.
    pub(crate) fn writing(&self) -> Option<&'static str> {
        self.job.as_ref().map(|_| "the import")
    }
}

/// The game files an outcome touched.
fn touched(outcomes: &[Outcome]) -> Vec<String> {
    outcomes.iter().flat_map(|o| o.written.iter().chain(&o.deleted)).cloned().collect()
}

/// What an import says in the log, and its one line summary; false when something was not imported.
fn report(outcomes: &[Outcome], refused: &[Refused]) -> (bool, String) {
    for o in outcomes {
        for p in &o.problems {
            let line = format!("{}: {p}", o.asset);
            match p.level {
                Level::Note => log::info(line),
                Level::Warning => log::warn(line),
                Level::Question | Level::Error => log::error(line),
            }
        }
    }

    for r in refused {
        log::error(format!("{}: {}", r.path.display(), r.why));
    }

    let done = outcomes.iter().filter(|o| o.imported()).count();
    let mut said = format!("{done} asset{} imported", if done == 1 { "" } else { "s" });
    let failed = outcomes.iter().filter(|o| !o.imported()).map(|o| {
        let why = o.problems.iter().find(|p| p.blocks()).map_or(String::new(), |p| p.text.clone());
        format!("{}: {why}", o.asset)
    });
    let failed: Vec<String> = failed.chain(refused.iter().map(|r| format!("{}: {}", r.path.display(), r.why))).collect();
    if let Some(first) = failed.first() {
        let more = if failed.len() > 1 { format!(" (and {} more, in the log)", failed.len() - 1) } else { String::new() };
        said = format!("{said}, {} not. {first}{more}", failed.len());
    }

    (failed.is_empty(), said)
}

impl Editor {
    fn import_project(&self) -> Project {
        Project::new(self.projects_dir(), self.settings_ref().paths().config_dir())
    }

    /// Runs an import command: `batch` looks at the files, on the import's thread.
    fn run_import(&mut self, name: &str, args: &[String], batch: impl FnOnce(&Project) -> Batch + Send + 'static) -> CommandResult {
        let line = (name.to_owned(), args.to_vec());
        if let Some(job) = &self.imports.job {
            if job.asked.as_ref() != Some(&line) {
                return CommandResult::fail("another import is still running");
            }

            if !job.worker.is_finished() {
                return CommandResult::success("").again();
            }

            let (ok, said) = self.finish_import();
            return if ok { CommandResult::success(said) } else { CommandResult::fail(said) };
        }

        let project = self.import_project();
        let vfs = self.vfs().cloned();
        let worker = std::thread::spawn(move || {
            let packs = |path: &str| {
                let vfs = vfs.as_ref()?;
                vfs.owners(path).iter().map(|&i| &vfs.packs()[i]).find(|p| !p.loose).map(|p| p.name.clone())
            };
            let batch = batch(&project);
            import(&project, batch, &packs, |i, all, name| {
                log::info(format!("importing {} of {all}: {name}", i + 1));
                true
            })
        });
        let asked = self.in_script().then_some(line);
        let waits = asked.is_some();
        self.imports.job = Some(Job { worker, asked });
        if waits { CommandResult::success("").again() } else { CommandResult::success("importing") }
    }

    /// Takes a finished import's outcome: the editor reads the new files from then on.
    fn finish_import(&mut self) -> (bool, String) {
        let Some(job) = self.imports.job.take() else { return (false, "no import".to_owned()) };
        match job.worker.join() {
            Ok((outcomes, refused)) => {
                self.loose_changed_all(&touched(&outcomes));
                report(&outcomes, &refused)
            }

            Err(_) => (false, "the import stopped: please report this".to_owned()),
        }
    }

    /// Per frame: an import no script waits for.
    pub(crate) fn poll_import(&mut self) {
        if self.imports.job.as_ref().is_some_and(|j| j.worker.is_finished() && (j.asked.is_none() || !self.running_script())) {
            let (ok, said) = self.finish_import();
            self.status(&said, !ok);
        }
    }
}

pub(crate) fn register(c: &mut CommandRegistry<Editor>) {
    c.add(
        "import",
        &format!("import <file or folder>... {}", wce_import::words::USAGE),
        "convert textures, and copy files the game reads as they are, into the project; a script waits for it",
        |e, a| match Choices::of(a) {
            Err(why) => CommandResult::fail(why),
            Ok((_, paths)) if paths.is_empty() => CommandResult::fail("usage: import <file or folder>..."),
            Ok((choices, paths)) => {
                let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
                e.run_import("import", a, move |project| look(project, &paths, &choices))
            }
        },
    );

    c.add(
        "reimport",
        &format!("reimport <asset>...|changed|all [from=original|project] {}", wce_import::words::USAGE),
        "import again what was imported before, with its settings (`imports` lists the names)",
        |e, a| {
            let (choices, names) = match Choices::of(a) {
                Err(why) => return CommandResult::fail(why),
                Ok((_, names)) if names.is_empty() => return CommandResult::fail("usage: reimport <asset>...|changed|all"),
                Ok(found) => found,
            };
            e.run_import("reimport", a, move |project| {
                let mut out = Batch::default();
                let mut add = |found: Result<PathBuf, String>, name: &str| {
                    let batch = match found {
                        Ok(settings) => reimport(project, &settings, &choices),
                        Err(why) => Batch { refused: vec![Refused { path: name.into(), why }], ..Batch::default() },
                    };
                    out.assets.extend(batch.assets);
                    out.refused.extend(batch.refused);
                };
                for name in &names {
                    if name == "all" || name == "changed" {
                        let all = list(project).into_values().filter(|(_, state)| name == "all" || state.stale() || state.broken.is_some());
                        all.for_each(|(settings, _)| add(Ok(settings), name));
                    } else {
                        add(find(project, name), name);
                    }
                }

                out
            })
        },
    );

    c.add(
        "delete_import",
        "delete_import <asset> [overwrite]",
        "delete what an import made, and the project's copies of its sources; files edited since stay unless overwrite",
        |e, a| {
            let (choices, names) = match Choices::of(a) {
                Err(why) => return CommandResult::fail(why),
                Ok(found) => found,
            };
            let [name] = &names[..] else { return CommandResult::fail("usage: delete_import <asset> [overwrite]") };
            if e.imports.job.is_some() {
                return CommandResult::fail("an import is still running");
            }

            let project = e.import_project();
            let outcome = match find(&project, name) {
                Ok(settings) => delete(&project, &settings, choices.overwrite),
                Err(why) => return CommandResult::fail(why),
            };
            e.loose_changed_all(&touched(std::slice::from_ref(&outcome)));
            let mut said = outcome.problems.iter().map(ToString::to_string).collect::<Vec<_>>();
            if outcome.imported() {
                said.insert(0, format!("{} deleted, with {} game file(s)", outcome.asset, outcome.deleted.len()));
                CommandResult::success(said.join("; "))
            } else {
                CommandResult::fail(said.join("; "))
            }
        },
    );

    c.add("imports", "imports", "what was imported into the project, and whether it is up to date", |e, _| {
        let all = list(&e.import_project());
        let lines: Vec<String> = all.iter().map(|(name, (_, state))| format!("{name}: {state}")).collect();
        CommandResult::success(if lines.is_empty() { "nothing was imported".to_owned() } else { lines.join("\n") })
    });
}
