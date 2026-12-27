//! Workspace orchestration reuses package admission and retained compiler
//! sessions. A selection never narrows an existing workspace lock's authority.
use super::*;

const MAX_MEMBERS: usize = 32;
const MAX_SESSIONS_FILES: usize = 1024;
const MAX_SESSIONS_BYTES: usize = 8 * 1024 * 1024;

struct Member {
    path: String,
    root: PathBuf,
    snapshot: runtime::ManifestSnapshot,
}
impl Member {
    fn library(&self) -> bool {
        self.snapshot.manifest.kind.as_deref() == Some("lib")
    }
    fn process(&self, options: &Options) -> bool {
        options
            .entry_mode
            .as_deref()
            .or(self.snapshot.manifest.entry_mode.as_deref())
            .unwrap_or("process")
            == "process"
    }
}

pub(super) struct Workspace {
    root: PathBuf,
    snapshot: runtime::ManifestSnapshot,
    members: Vec<Member>,
    defaults: Vec<usize>,
    current: Option<usize>,
    registry_budget: Option<crate::project_registry::Allowance>,
}

fn member_path(value: &str) -> Result<(), String> {
    if value == "." {
        return Ok(());
    }
    if value.is_empty()
        || value.len() > 4096
        || value.contains(['\\', ':', '*', '?', '[', ']'])
        || value.chars().any(char::is_control)
        || value.split('/').count() > 32
        || value
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.len() > 255)
    {
        return Err("workspace members must be exact relative directories without globs, `..`, or special path components".into());
    }
    Ok(())
}

fn member_directory(root: &Path, value: &str) -> Result<PathBuf, String> {
    member_path(value)?;
    #[cfg(windows)]
    {
        frontend::verify_windows_workspace_member(root, value)
    }
    #[cfg(not(windows))]
    {
        let mut path = root.to_path_buf();
        if value != "." {
            for part in value.split('/') {
                path.push(part);
                let metadata = fs::symlink_metadata(&path)
                    .map_err(|error| format!("cannot inspect workspace member {value}: {error}"))?;
                if !metadata.file_type().is_dir() {
                    return Err(format!(
                    "workspace member {value} must use ordinary directories without symbolic links"
                ));
                }
            }
        }
        let canonical = fs::canonicalize(&path)
            .map_err(|error| format!("cannot open workspace member {value}: {error}"))?;
        if !canonical.starts_with(root) {
            return Err(format!("workspace member {value} escapes its workspace"));
        }
        Ok(canonical)
    }
}

pub(super) fn discover() -> Result<Option<Workspace>, String> {
    discover_with_registry_budget(None)
}

pub(super) fn discover_with_registry_budget(
    registry_budget: Option<crate::project_registry::Allowance>,
) -> Result<Option<Workspace>, String> {
    let cwd = fs::canonicalize(
        std::env::current_dir()
            .map_err(|error| format!("cannot read current directory: {error}"))?,
    )
    .map_err(|error| format!("cannot locate workspace: {error}"))?;
    let mut found = None;
    for (depth, directory) in cwd.ancestors().enumerate() {
        if depth > 64 {
            return Err("workspace discovery exceeds 64 ancestor directories".into());
        }
        let path = directory.join("oxid.toml");
        let declared = path.is_file() && runtime::workspace_declaration(&path)?.is_some();
        if !declared && project_lock::has_workspace_marker(directory)? {
            return Err(format!("workspace lock at {} requires its [workspace] manifest declaration; restore the manifest before running member commands", directory.display()));
        }
        if declared {
            if found.is_some() {
                return Err("nested workspaces are unsupported".into());
            }
            found = Some(directory.to_owned());
        }
    }
    let Some(root) = found else {
        return Ok(None);
    };
    let mut reader = RegularProjectReader::new(root.clone(), true, true);
    reader.registry_budget = registry_budget;
    let snapshot = reader.manifest(&root.join("oxid.toml"))?;
    load_roster(root, &cwd, snapshot, &mut reader).map(Some)
}

/// Reuse workspace member/default/nesting admission with already retained root
/// bytes and a caller-supplied bounded manifest reader. No cwd mutation.
pub(super) fn load_roster(
    root: PathBuf,
    cwd: &Path,
    snapshot: runtime::ManifestSnapshot,
    reader: &mut dyn ProjectReader,
) -> Result<Workspace, String> {
    reader.registry_manifest(&snapshot)?;
    let declaration = snapshot
        .workspace
        .as_ref()
        .ok_or("workspace declaration changed during discovery")?;
    if declaration.edition.as_deref() != Some("typed-preview") {
        return Err("workspace requires explicit edition = \"typed-preview\"".into());
    }
    validate_settings(&snapshot.manifest)?;
    let package_root = snapshot.manifest.edition.is_some()
        || snapshot.manifest.name.is_some()
        || snapshot.manifest.entry.is_some()
        || snapshot.manifest.version.is_some();
    if !package_root
        && (!snapshot.manifest.dependencies.is_empty()
            || !snapshot.manifest.tests.is_empty()
            || snapshot.manifest.kind.is_some()
            || snapshot.manifest.backend.is_some()
            || snapshot.manifest.target.is_some()
            || snapshot.manifest.profile.is_some()
            || snapshot.manifest.reproducible.is_some()
            || snapshot.manifest.debug_info.is_some()
            || snapshot.manifest.entry_mode.is_some()
            || snapshot.manifest.heap_limit.is_some()
            || !snapshot.manifest.scripts.is_empty()
            || !snapshot.manifest.features.is_empty())
    {
        return Err("virtual workspace roots cannot declare package dependencies, targets, tests or features".into());
    }
    let mut paths = declaration
        .members
        .clone()
        .ok_or("workspace requires a members array")?;
    if package_root && !paths.iter().any(|path| path == ".") {
        paths.push(".".into());
    }
    if paths.is_empty() || paths.len() > MAX_MEMBERS {
        return Err("workspace requires between 1 and 32 members".into());
    }
    paths.sort();
    let mut members = Vec::new();
    let mut identities = HashSet::new();
    for path in paths {
        if path == "." && !package_root {
            return Err("a virtual workspace root cannot also be a package member".into());
        }
        let directory = member_directory(&root, &path)?;
        if !identities.insert(directory.clone()) {
            return Err(format!("duplicate canonical workspace member {path}"));
        }
        let member_snapshot = if directory == root {
            snapshot.clone()
        } else {
            reader.manifest(&directory.join("oxid.toml"))?
        };
        if member_snapshot.manifest.edition.as_deref() != Some("typed-preview") {
            return Err(format!("workspace member {path} requires explicit typed-preview edition; mixed legacy workspaces are unsupported"));
        }
        if member_snapshot.workspace.is_some() && directory != root {
            return Err(format!("nested workspace at member {path} is unsupported"));
        }
        validate_settings(&member_snapshot.manifest)?;
        let name = member_snapshot
            .manifest
            .name
            .as_deref()
            .ok_or_else(|| format!("workspace member {path} requires a project name"))?;
        validate_name(name)?;
        if directory != root {
            match fs::symlink_metadata(directory.join("oxid.lock")) {
                Ok(_) => return Err(format!("workspace member {path} has a conflicting local oxid.lock; workspace commands use only the root lock")),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {},
                Err(error) => return Err(format!("cannot inspect member lock {path}: {error}")),
            }
        }
        members.push(Member {
            path,
            root: directory,
            snapshot: member_snapshot,
        });
    }
    let defaults = match &declaration.default_members {
        None => (0..members.len()).collect(),
        Some(paths) => {
            if paths.is_empty() {
                return Err("workspace default-members must not be empty".into());
            }
            let mut selected = Vec::new();
            for path in paths {
                member_path(path)?;
                let index = members
                    .iter()
                    .position(|member| &member.path == path)
                    .ok_or_else(|| {
                        format!("workspace default-member {path} is not declared in members")
                    })?;
                if selected.contains(&index) {
                    return Err(format!("duplicate workspace default-member {path}"));
                }
                selected.push(index);
            }
            selected.sort();
            selected
        }
    };
    let nearest = cwd
        .ancestors()
        .take_while(|directory| directory.starts_with(&root))
        .find(|directory| directory.join("oxid.toml").is_file());
    let current = if cwd == root {
        None
    } else {
        nearest.and_then(|directory| members.iter().position(|member| member.root == directory))
    };
    if nearest.is_some_and(|directory| directory != root) && current.is_none() {
        return Err("current package is not a declared workspace member".into());
    }
    Ok(Workspace {
        root,
        snapshot,
        members,
        defaults,
        current,
        registry_budget: reader.registry_allowance(),
    })
}

impl Workspace {
    pub(super) fn into_root(self) -> PathBuf {
        self.root
    }

    pub(super) fn publication(
        &self,
        selection: Option<&str>,
        budget: crate::project_registry::Allowance,
    ) -> Result<
        (
            PathBuf,
            runtime::ManifestSnapshot,
            Vec<PackageGraph>,
            usize,
            project_lock::Existing,
        ),
        String,
    > {
        let mut allowance = budget.borrow_mut();
        let options = Options {
            package: selection.map(|value| allowance.text(value)).transpose()?,
            words: {
                let mut words = Vec::new();
                allowance.reserve(&mut words, 1)?;
                words.push(allowance.text("check")?);
                words
            },
            ..Options::default()
        };
        let selected = allowance.scoped(
            2 * self.members.len().max(4).next_power_of_two() * std::mem::size_of::<usize>(),
            || self.selected(&options),
            |selected| Ok(selected.capacity() * std::mem::size_of::<usize>()),
        )?;
        if selected.len() != 1 {
            return Err(
                "publish requires exactly one library member; select it with --package".into(),
            );
        }
        let index = selected[0];
        crate::project_registry::publication_manifest(&self.members[index].snapshot.manifest)?;
        let existing = project_lock::read_registry(&self.root, true, true, &mut allowance)?
            .ok_or("publish requires the existing author lock")?;
        let mut reader = RegularProjectReader::new(allowance.path(&self.root)?, true, true);
        let mut scope = Vec::new();
        allowance.reserve(&mut scope, self.members.len())?;
        scope.extend(0..self.members.len());
        let owner = allowance.path(&self.root)?;
        let snapshot = crate::project_registry::clone_manifest(&self.snapshot, &mut allowance)?;
        drop(allowance);
        reader.registry_budget = Some(budget);
        let graphs = self.graphs_with_reader(&scope, &mut reader)?;
        Ok((owner, snapshot, graphs, index, existing))
    }
    pub(super) fn source_members(
        &self,
    ) -> impl Iterator<Item = (&Path, &runtime::ManifestSnapshot)> {
        self.members
            .iter()
            .map(|member| (member.root.as_path(), &member.snapshot))
    }

    fn graphs(
        &self,
        scope: &[usize],
        locked: bool,
        offline: bool,
        registry_no_fetch: bool,
        registry_update: bool,
        registry_budget: Option<crate::project_registry::Allowance>,
    ) -> Result<Vec<PackageGraph>, String> {
        let mut reader = RegularProjectReader::new(self.root.clone(), locked, offline);
        reader.registry_budget = registry_budget;
        reader.registry_no_fetch = registry_no_fetch;
        reader.registry_update = registry_update;
        self.graphs_with_reader(scope, &mut reader)
    }
    fn graphs_with_reader(
        &self,
        scope: &[usize],
        reader: &mut RegularProjectReader,
    ) -> Result<Vec<PackageGraph>, String> {
        let mut graphs = Vec::new();
        let mut nodes = 0usize;
        let mut edges = 0usize;
        for &index in scope {
            let graph = package_graph_with(
                &self.members[index].root,
                &self.members[index].snapshot,
                reader,
            )?;
            nodes += graph.specs.len();
            edges += graph
                .specs
                .iter()
                .map(|package| package.dependencies.len())
                .sum::<usize>();
            if nodes > 256 || edges > 1024 {
                return Err(
                    "workspace exceeds the aggregate 256-package or 1024-edge session limit".into(),
                );
            }
            for dependency in graph.specs.iter().skip(1) {
                if self
                    .members
                    .iter()
                    .any(|member| member.root == dependency.root && !member.library())
                {
                    return Err("binary workspace members cannot be imported as library dependencies; declare kind = \"lib\"".into());
                }
            }
            if let Some(budget) = &reader.registry_budget {
                budget.borrow_mut().reserve(&mut graphs, 1)?;
            }
            graphs.push(graph);
        }
        Ok(graphs)
    }

    fn lock_snapshot(
        &self,
        graphs: &[PackageGraph],
        prepared: &[frontend::PreparedPackageProject<'_>],
    ) -> Result<project_lock::Snapshot, String> {
        for (graph, prepared) in graphs.iter().zip(prepared) {
            graph.verify_registries(prepared)?;
        }
        if let Some(origins) = graphs.iter().find_map(|graph| graph.registries.as_ref()) {
            let allowance = &origins.allowance;
            let mut fingerprints = Vec::new();
            allowance
                .borrow_mut()
                .reserve(&mut fingerprints, graphs.len())?;
            for (graph, session) in graphs.iter().zip(prepared) {
                fingerprints.push(registry::publication_fingerprints(
                    session, graph, allowance,
                )?);
            }
            let mut inputs = Vec::new();
            allowance.borrow_mut().reserve(&mut inputs, graphs.len())?;
            for (graph, fingerprints) in graphs.iter().zip(&fingerprints) {
                inputs.push(project_lock::WorkspaceInputs {
                    graph: &graph.specs,
                    manifests: &graph.manifests,
                    fingerprints,
                });
            }
            let expected = project_lock::expected_registry_workspace(
                &self.root,
                &self.snapshot.digest,
                &inputs,
                &mut allowance.borrow_mut(),
            )?;
            return expected.with_registries(
                &self.root,
                graphs.iter().flat_map(PackageGraph::registry_pins),
            );
        }
        let fingerprints = prepared
            .iter()
            .enumerate()
            .map(|(slot, session)| session.workspace_fingerprints(&graphs[slot].specs[0]))
            .collect::<Result<Vec<_>, _>>()?;
        let inputs = graphs
            .iter()
            .enumerate()
            .map(|(slot, graph)| project_lock::WorkspaceInputs {
                graph: &graph.specs,
                manifests: &graph.manifests,
                fingerprints: &fingerprints[slot],
            })
            .collect::<Vec<_>>();
        project_lock::expected_workspace(&self.root, &self.snapshot.digest, &inputs)?
            .with_registries(
                &self.root,
                graphs.iter().flat_map(PackageGraph::registry_pins),
            )
    }

    pub(super) fn validate_for_doctor(&self) -> Result<String, String> {
        let mut registry_budget = self.registry_budget.clone();
        let existing =
            project_lock::read_with_registry(&self.root, false, true, &mut registry_budget)?;
        let scope = (0..self.members.len()).collect::<Vec<_>>();
        let graphs = self.graphs(&scope, true, true, true, false, registry_budget)?;
        let mut prepared = Vec::new();
        let (mut files, mut bytes) = (0, 0);
        for graph in &graphs {
            let session = frontend::prepare_package_project(&graph.specs, None)
                .map_err(|error| error.message())?;
            add_usage(&session, &mut files, &mut bytes)?;
            prepared.push(session);
        }
        project_lock::verify(&self.lock_snapshot(&graphs, &prepared)?, existing.as_ref())?;
        let packages = graphs
            .iter()
            .flat_map(|graph| graph.specs.iter().map(|package| &package.root))
            .collect::<HashSet<_>>()
            .len();
        Ok(format!("{} workspace member(s) and {packages} local package(s) admitted; {}. Workspace sources were parsed, not executed or type checked",
            self.members.len(), if existing.is_some() { "workspace oxid.lock verified against retained inputs" } else { "workspace oxid.lock absent (optional); reproducibility is not locked" }))
    }

    pub(super) fn process_run(&self, options: &Options) -> bool {
        options.command() == "run"
            && self
                .selected(options)
                .ok()
                .filter(|selected| selected.len() == 1)
                .map_or(
                    options.entry_mode.as_deref() != Some("result"),
                    |selected| self.members[selected[0]].process(options),
                )
    }

    fn selected(&self, options: &Options) -> Result<Vec<usize>, String> {
        options.validate_workspace_options()?;
        if options.project_test.is_some() {
            let cwd = fs::canonicalize(
                std::env::current_dir()
                    .map_err(|error| format!("cannot read test directory: {error}"))?,
            )
            .map_err(|error| format!("cannot locate test member: {error}"))?;
            let index = self
                .members
                .iter()
                .position(|member| member.root == cwd)
                .ok_or("internal workspace test invocation requires the member root directory")?;
            return Ok(vec![index]);
        }
        if options.workspace {
            return Ok((0..self.members.len()).collect());
        }
        if let Some(selector) = &options.package {
            if let Some(index) = self
                .members
                .iter()
                .position(|member| &member.path == selector)
            {
                return Ok(vec![index]);
            }
            let matching = self
                .members
                .iter()
                .enumerate()
                .filter(|(_, member)| member.snapshot.manifest.name.as_deref() == Some(selector))
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            return match matching.as_slice() {
                [index] => Ok(vec![*index]),
                [] => Err(format!("unknown workspace member `{selector}`")),
                _ => Err(format!(
                    "workspace member name `{selector}` is ambiguous; select an exact member path"
                )),
            };
        }
        Ok(self
            .current
            .map_or_else(|| self.defaults.clone(), |index| vec![index]))
    }

    pub(super) fn execute(
        &self,
        options: &Options,
        mut sessions: Option<&mut Vec<frontend::BuildSession>>,
    ) -> Result<i32, String> {
        options.validate_lock_options()?;
        let mut selected = self.selected(options)?;
        if options.command() == "fmt" {
            return formatting::execute(
                options,
                &self.root,
                selected.into_iter().map(|index| {
                    let member = &self.members[index];
                    (member.root.as_path(), &member.snapshot.manifest)
                }),
            );
        }
        let documentation_version = if options.versioned_docs {
            let [index] = selected.as_slice() else {
                return Err("versioned docs require one package; select it with --package".into());
            };
            let version = documentation::version(&self.members[*index].snapshot.manifest)?;
            if self.members.iter().enumerate().any(|(other, member)| {
                other != *index && version.matches(&member.snapshot.manifest)
            }) {
                return Err(
                    "two workspace members share this documentation name and version".into(),
                );
            }
            Some(version)
        } else {
            None
        };
        if options.command() == "test" {
            options.test_parallelism()?;
            options.validate_test_filter()?;
        }
        let library = if options.command() == "library" {
            let [index] = selected.as_slice() else {
                return Err(
                    "oxid library requires one library member; select it with --package".into(),
                );
            };
            Some(library_options(
                options,
                &self.members[*index].snapshot.manifest,
            )?)
        } else {
            None
        };
        let build_options = match options.command() {
            "build" => validate_build_options(options)?,
            "library" => BuildOptions::default(),
            "check" | "run" | "test" | "lock" | "doc" => {
                if options.words.len() != 1
                    && !(matches!(options.command(), "check" | "run")
                        && options.words.len() == 2
                        && options.words[1] == "--")
                {
                    return Err(format!(
                        "unsupported options for workspace {}",
                        options.command()
                    ));
                }
                BuildOptions::default()
            }
            command => {
                return Err(format!(
                    "command `{command}` is unavailable for typed workspaces"
                ))
            }
        };
        let native_settings: Vec<_> = if options.command() == "build" {
            selected
                .iter()
                .map(|&index| build_options.resolve(&self.members[index].snapshot.manifest))
                .collect::<Result<_, _>>()?
        } else {
            Vec::new()
        };
        if matches!(options.command(), "check" | "test" | "lock" | "doc")
            && options.entry_mode.is_some()
        {
            return Err(format!(
                "workspace {} does not accept --entry-mode",
                options.command()
            ));
        }
        if options.test_doc {
            selected.retain(|&index| self.members[index].library());
            if selected.is_empty() {
                return Err("oxid test --doc requires a library package".into());
            }
        } else if options.command() == "test" && options.test_filter.is_some() {
            selected.retain(|&index| {
                let member = &self.members[index];
                member
                    .snapshot
                    .manifest
                    .tests
                    .keys()
                    .any(|name| options.test_matches(Some(&member.path), name))
            });
            if selected.is_empty() {
                return Err(options.unmatched_test_filter());
            }
        }
        let test_child = options.project_test.is_some();
        if options.command() == "run"
            && (selected.len() != 1 || self.members[selected[0]].library() && !test_child)
        {
            return Err(
                "workspace run requires one binary member; select it with --package".into(),
            );
        }
        if options.command() == "build"
            && selected.len() == 1
            && self.members[selected[0]].library()
            && !options.workspace
        {
            return Err("library packages do not produce standalone executables; use check or build --workspace".into());
        }
        let process = options.command() == "run" && self.members[selected[0]].process(options);
        if process && options.json() {
            return Ok(frontend::process_package_project(
                &[],
                None,
                frontend::PackageCommand::Run,
                true,
                true,
            ));
        }
        let mut timings = BuildTimings::start(options);
        let mut registry_budget = self.registry_budget.clone();
        let existing = project_lock::read_with_registry(
            &self.root,
            options.requires_lock(),
            true,
            &mut registry_budget,
        )?;
        let scope = if existing.is_some() || options.command() == "lock" {
            (0..self.members.len()).collect::<Vec<_>>()
        } else {
            selected.clone()
        };
        let graphs = self.graphs(
            &scope,
            options.requires_lock(),
            options.offline || options.frozen,
            options.command() == "doc" || options.test_doc,
            options.update,
            registry_budget,
        )?;
        if let Some(timings) = &mut timings {
            timings.record("Resolve dependencies");
        }
        if let Some(caches) = sessions.as_mut() {
            caches.resize_with(scope.len(), frontend::BuildSession::default);
        }
        let mut prepared = Vec::new();
        let mut files = 0usize;
        let mut bytes = 0usize;
        for (slot, &index) in scope.iter().enumerate() {
            let member = &self.members[index];
            let select_test_entry = (options.command() == "test"
                && !options.test_doc
                && (options.test_filter.is_none() || selected.contains(&index)))
                || (test_child && (options.test_filter.is_none() || selected == [index]));
            let entry =
                if !member.library() && select_test_entry {
                    let name = if selected == [index] {
                        options.project_test.as_ref()
                    } else {
                        None
                    };
                    let declared =
                        match name {
                            Some(name) => {
                                Some(member.snapshot.manifest.tests.get(name).ok_or_else(|| {
                                    format!("unknown declared project test `{name}`")
                                })?)
                            }
                            None => member
                                .snapshot
                                .manifest
                                .tests
                                .iter()
                                .filter(|(name, _)| options.test_matches(Some(&member.path), name))
                                .min_by_key(|(name, _)| *name)
                                .map(|(_, test)| test),
                        };
                    declared
                        .map(|test| local_source(&member.root, &test.path))
                        .transpose()?
                } else {
                    None
                };
            let preparation = match sessions.as_mut() {
                Some(caches) => caches[slot].prepare(&graphs[slot].specs, scope.len()),
                None => frontend::prepare_package_project(&graphs[slot].specs, entry.as_deref()),
            };
            let session = match preparation {
                Ok(session) => session,
                Err(error) if options.command() == "lock" => return Err(error.message()),
                Err(error) => {
                    return Ok(error.report(
                        if options.command() == "run" {
                            frontend::PackageCommand::Run
                        } else {
                            frontend::PackageCommand::Check
                        },
                        options.json(),
                        process,
                    ))
                }
            };
            add_usage(&session, &mut files, &mut bytes)?;
            prepared.push(session);
        }
        let expected = self.lock_snapshot(&graphs, &prepared)?;
        if options.command() == "lock" {
            let changed =
                if let Some(origins) = graphs.iter().find_map(|graph| graph.registries.as_ref()) {
                    project_lock::publish_registry(
                        &self.root,
                        &expected,
                        existing.as_ref(),
                        options.update,
                        &mut origins.allowance.borrow_mut(),
                    )?
                } else {
                    project_lock::publish(&self.root, &expected, existing.as_ref(), options.update)?
                };
            output(options, &format!("{{\"schema_version\":1,\"edition\":\"typed-preview\",\"kind\":\"workspace-lock-summary\",\"success\":true,\"members\":{},\"changed\":{changed}}}", self.members.len()), if changed { "workspace lock written" } else { "workspace lock verified" })?;
            return Ok(0);
        }
        project_lock::verify(&expected, existing.as_ref())?;
        if let Some(request) = library {
            let slot = scope
                .iter()
                .position(|&index| index == selected[0])
                .expect("selected library member has a prepared graph");
            return Ok(prepared[slot].compile_library(&request[0], &graphs[slot].specs));
        }
        if options.test_doc {
            return test_runner::documentation(
                options,
                selected.iter().map(|&index| {
                    let slot = scope
                        .iter()
                        .position(|&candidate| candidate == index)
                        .expect("selected library");
                    (
                        Some(self.members[index].path.as_str()),
                        &graphs[slot],
                        &prepared[slot],
                    )
                }),
            );
        }
        if options.command() == "doc" {
            let mut pages = Vec::new();
            let mut remaining = documentation::remaining();
            for &index in &selected {
                let slot = scope
                    .iter()
                    .position(|candidate| *candidate == index)
                    .expect("selected session");
                pages.push(documentation::fragment(
                    &prepared[slot],
                    &self.members[index].snapshot.manifest,
                    &mut remaining,
                )?);
            }
            return documentation::publish(&self.root, &pages, documentation_version, options);
        }
        if test_child {
            let index = selected[0];
            let slot = scope
                .iter()
                .position(|candidate| *candidate == index)
                .expect("selected session");
            let member = &self.members[index];
            let name = options.project_test.as_ref().expect("test child");
            let test = member
                .snapshot
                .manifest
                .tests
                .get(name)
                .ok_or_else(|| format!("unknown declared project test `{name}`"))?;
            let entry = local_source(&member.root, &test.path)?;
            let execution = execution_policy(&member.snapshot.manifest)?;
            let library_test;
            let session = if member.library() {
                library_test = frontend::prepare_package_project(&graphs[slot].specs, Some(&entry))
                    .map_err(|error| error.message())?;
                graphs[slot].verify_registries(&library_test)?;
                verify_test_dependencies(&prepared[slot], &library_test)?;
                &library_test
            } else {
                &prepared[slot]
            };
            if let Some(expected) = &test.compile_error {
                session.expect_check_error(expected)?;
                return Ok(0);
            }
            return Ok(session.execute_with_execution(
                frontend::PackageCommand::Run,
                false,
                true,
                execution,
            ));
        }
        if options.command() == "test" {
            return self.tests(
                options,
                &selected,
                &scope,
                &graphs,
                &prepared,
                existing.is_some(),
                files,
                bytes,
            );
        }
        let incremental = build_options.incremental || sessions.is_some();
        let retain = |projects: Vec<frontend::PreparedPackageProject<'_>>| {
            if let Some(caches) = sessions {
                for (cache, project) in caches.iter_mut().zip(projects) {
                    cache.retain(project);
                }
            }
        };
        if options.command() != "check" {
            for (selection, &index) in selected.iter().enumerate() {
                let slot = scope
                    .iter()
                    .position(|candidate| *candidate == index)
                    .expect("selected session");
                let member = &self.members[index];
                let native = options.command() == "build" && !member.library();
                let status = if native {
                    prepared[slot].workspace_preflight_with_native_settings(
                        options.json(),
                        member.process(options),
                        &native_settings[selection],
                        &self.root,
                    )
                } else {
                    prepared[slot].workspace_preflight(options.json(), process, false, process)
                };
                if status != 0 {
                    retain(prepared);
                    return Ok(status);
                }
            }
        }
        if options.command() == "run" {
            let slot = scope
                .iter()
                .position(|candidate| *candidate == selected[0])
                .expect("selected session");
            return Ok(prepared[slot].execute_with_execution(
                frontend::PackageCommand::Run,
                options.json(),
                process,
                execution_policy(&self.members[selected[0]].snapshot.manifest)?,
            ));
        }
        if let Some(timings) = &mut timings {
            timings.record("Prepare sources and verify lock");
        }
        let jobs = build_options.jobs.map_or(1, NonZeroUsize::get).min(4);
        let mut failed = 0;
        let plan = selected
            .iter()
            .enumerate()
            .map(|(selection, &index)| {
                let slot = scope
                    .iter()
                    .position(|&candidate| candidate == index)
                    .expect("selected session");
                let member = &self.members[index];
                let native = if options.command() == "build" && !member.library() {
                    let name = member
                        .snapshot
                        .manifest
                        .name
                        .as_deref()
                        .expect("admitted name");
                    let artifact = member
                        .root
                        .join(".oxid/bin")
                        .join(frontend::NativeBuildSettings::executable_name(name));
                    let path = artifact
                        .into_os_string()
                        .into_string()
                        .map_err(|_| "workspace output path must be UTF-8")?;
                    Some((path, native_settings[selection]))
                } else {
                    None
                };
                Ok::<_, String>((index, &prepared[slot], member.process(options), native))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let root = &self.root;
        for batch in plan.chunks(jobs) {
            let results = ordered_batch(batch, |(_, project, process, native)| {
                native.as_ref().map(|(output, settings)| {
                    project.compile_native(output, true, incremental, *process, settings, root)
                })
            })?;
            for ((index, project, process, _), result) in batch.iter().zip(results) {
                let member = &self.members[*index];
                let status = match result {
                    Some(build) => project.report_build(build, options.json()),
                    None => {
                        project.execute(frontend::PackageCommand::Check, options.json(), *process)
                    }
                };
                failed += usize::from(status != 0);
                let state = if status != 0 {
                    "failed"
                } else if options.command() == "build" && member.library() {
                    "checked-library"
                } else {
                    "ok"
                };
                output(options, &format!("{{\"schema_version\":1,\"edition\":\"typed-preview\",\"kind\":\"workspace-member\",\"member\":{},\"status\":{}}}", json_string(&member.path), json_string(state)), &format!("{}: {state}", member.path))?;
            }
        }
        retain(prepared);
        if failed == 0 {
            if let Some(mut timings) = timings {
                timings.record("Build selected members");
                timings.report(options)?;
            }
        }
        summary(options, selected.len(), failed)?;
        Ok(i32::from(failed != 0))
    }

    #[allow(clippy::too_many_arguments)]
    fn tests(
        &self,
        options: &Options,
        selected: &[usize],
        scope: &[usize],
        graphs: &[PackageGraph],
        prepared: &[frontend::PreparedPackageProject<'_>],
        locked: bool,
        mut files: usize,
        mut bytes: usize,
    ) -> Result<i32, String> {
        let mut tests = Vec::new();
        let mut sessions = Vec::new();
        for &index in selected {
            let member = &self.members[index];
            let slot = scope
                .iter()
                .position(|candidate| *candidate == index)
                .expect("selected session");
            let mut declared = member
                .snapshot
                .manifest
                .tests
                .iter()
                .filter(|(name, _)| options.test_matches(Some(&member.path), name))
                .collect::<Vec<_>>();
            declared.sort_by_key(|(name, _)| *name);
            for (name, test) in declared {
                if name.len() > 255 || name.is_empty() || name.chars().any(char::is_control) {
                    return Err("workspace test names must be nonempty bounded text without control characters".into());
                }
                if tests.len() == 256 {
                    return Err("workspace exceeds the 256-test limit".into());
                }
                let entry = local_source(&member.root, &test.path)?;
                let session = frontend::prepare_package_project(&graphs[slot].specs, Some(&entry))
                    .map_err(|error| error.message())?;
                graphs[slot].verify_registries(&session)?;
                add_usage(&session, &mut files, &mut bytes)?;
                verify_test_dependencies(&prepared[slot], &session)?;
                if test.compile_error.is_none() {
                    let status = session.workspace_preflight(options.json(), true, false, false);
                    if status != 0 {
                        return Ok(status);
                    }
                }
                sessions.push(session);
                tests.push(test_runner::TestRun {
                    root: &member.root,
                    member: Some(&member.path),
                    name,
                });
            }
        }
        if options.test_list {
            test_runner::list(&tests, options)?;
            return Ok(0);
        }
        let passed = test_runner::run(&tests, options, locked, |test, result| {
            let member = test.member.expect("workspace test member");
            let name = test.name;
            let passed = result.status.success();
            if options.json() {
                output(options, &format!("{{\"schema_version\":1,\"edition\":\"typed-preview\",\"kind\":\"test-result\",\"member\":{},\"name\":{},\"success\":{passed},\"exit_status\":{},\"stdout\":{},\"stderr\":{}}}", json_string(member), json_string(name), result.status.code().map_or("null".into(), |code| code.to_string()), json_string(&String::from_utf8_lossy(&result.stdout)), json_string(&String::from_utf8_lossy(&result.stderr))), "")?;
            } else {
                output(
                    options,
                    "",
                    &format!(
                        "test {member}::{name}: {} ({})",
                        if passed { "ok" } else { "FAILED" },
                        result.status
                    ),
                )?;
                let mut stderr = io::stderr().lock();
                stderr
                    .write_all(&result.stdout)
                    .and_then(|()| stderr.write_all(&result.stderr))
                    .map_err(|error| format!("cannot report workspace test: {error}"))?;
            }
            Ok(())
        })?;
        let failed = tests.len() - passed;
        summary(options, tests.len(), failed)?;
        Ok(i32::from(failed != 0))
    }
}

fn verify_test_dependencies(
    normal: &frontend::PreparedPackageProject<'_>,
    test: &frontend::PreparedPackageProject<'_>,
) -> Result<(), String> {
    if normal.dependency_fingerprints() != test.dependency_fingerprints() {
        return Err(
            "workspace dependency sources changed while preparing tests; retry the command".into(),
        );
    }
    Ok(())
}

/// The caller caps each batch and completes workspace preflight before
/// scheduling native tools. Join in input order to keep the CLI deterministic.
fn ordered_batch<T: Sync, R: Send>(
    inputs: &[T],
    build: impl Fn(&T) -> R + Sync,
) -> Result<Vec<R>, String> {
    if inputs.len() <= 1 {
        return Ok(inputs.iter().map(build).collect());
    }
    std::thread::scope(|scope| {
        let mut workers = Vec::with_capacity(inputs.len());
        let build = &build;
        for input in inputs {
            let worker = std::thread::Builder::new()
                .name("oxid-build".into())
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, move || build(input))
                .map_err(|error| format!("cannot start build worker: {error}"))?;
            workers.push(worker);
        }
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .map_err(|_| "build worker stopped unexpectedly".to_owned())
            })
            .collect()
    })
}

fn add_usage(
    session: &frontend::PreparedPackageProject<'_>,
    files: &mut usize,
    bytes: &mut usize,
) -> Result<(), String> {
    let (loaded_files, loaded_bytes) = session.input_usage();
    *files = files
        .checked_add(loaded_files)
        .ok_or("workspace source count overflow")?;
    *bytes = bytes
        .checked_add(loaded_bytes)
        .ok_or("workspace source size overflow")?;
    if *files > MAX_SESSIONS_FILES || *bytes > MAX_SESSIONS_BYTES {
        return Err(
            "workspace exceeds the aggregate 1024-file or 8 MiB retained source limit".into(),
        );
    }
    Ok(())
}

fn output(options: &Options, json: &str, human: &str) -> Result<(), String> {
    let result = if options.json() {
        io::stdout()
            .lock()
            .write_all(format!("{json}\n").as_bytes())
    } else {
        io::stderr()
            .lock()
            .write_all(format!("{human}\n").as_bytes())
    };
    result.map_err(|error| format!("cannot report workspace result: {error}"))
}

fn summary(options: &Options, total: usize, failed: usize) -> Result<(), String> {
    output(options, &format!("{{\"schema_version\":1,\"edition\":\"typed-preview\",\"kind\":\"workspace-summary\",\"operation\":{},\"success\":{},\"total\":{total},\"failed\":{failed}}}", json_string(options.command()), failed == 0), &format!("workspace {}: {} passed; {failed} failed", options.command(), total - failed))
}
