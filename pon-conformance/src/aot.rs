use std::{
	collections::BTreeMap,
	env,
	fmt::Write as _,
	fs,
	path::{Path, PathBuf},
	process::Command,
	time::Duration,
};

use anyhow::{Context, Result};

use crate::{
	full, ratchet,
	scoreboard::{Scoreboard, Status},
	suite::{self, RunResult},
};

const AOT_SUBSET_SUITE_NAME: &str = "cpython-aot-subset";
pub const AOT_PARITY_SUITE_NAME: &str = "aot-parity";
pub const AOT_PARITY_RESULTS_FILE: &str = "aot-parity.json";
pub const AOT_PARITY_FLOOR_FILE: &str = "aot-parity-floor.json";

/// Default wall-clock cap in seconds for each `pon build` and AoT-executable
/// subprocess; override with `PON_AOT_TIMEOUT_SECS`. A timed-out subprocess
/// classifies as a failure with a `timed out after <N>s` detail — no other
/// classification changes.
const AOT_DEFAULT_TIMEOUT_SECS: u64 = 60;

/// Static scripts that can be built as closed AoT units: no eval/exec, no
/// dynamic imports, and no extension-module dependency. Increase
/// `AOT_MIN_PASS_COUNT` and populate `AOT_FLOOR_MODULES` when the orchestrated
/// exit gate establishes a new green floor.
const AOT_SUBSET: &[&str] = &[
	"pon-conformance/corpus/hello.py",
	"pon-conformance/corpus/arithmetic.py",
	"pon-conformance/corpus/import_util.py",
	"pon-conformance/corpus/from_util_import_name.py",
	"corpus/match.py",
	"corpus/dict_list_str_methods.py",
	"corpus/exceptions.py",
	"corpus/generators.py",
	"corpus/classes.py",
	"corpus/tstrings.py",
];

const AOT_MIN_PASS_COUNT: usize = 0;
const AOT_FLOOR_MODULES: &[&str] = &[];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AotParityStatus {
	Pass,
	Fail,
	Refused,
	Error,
}

impl AotParityStatus {
	fn as_str(self) -> &'static str {
		match self {
			Self::Pass => "aot-pass",
			Self::Fail => "aot-fail",
			Self::Refused => "aot-refused",
			Self::Error => "aot-error",
		}
	}

	fn scoreboard_status(self) -> Status {
		match self {
			Self::Pass => Status::Pass,
			Self::Fail | Self::Error => Status::Fail,
			Self::Refused => Status::Unsupported,
		}
	}
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct AotParityRecord {
	module: String,
	status: AotParityStatus,
	detail: Option<String>,
}

impl AotParityRecord {
	fn new(module: String, status: AotParityStatus, detail: Option<String>) -> Self {
		Self { module, status, detail }
	}
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AotParityReport {
	scoreboard: Scoreboard,
	records:    Vec<AotParityRecord>,
}

impl AotParityReport {
	fn new(cpython_tag: String) -> Self {
		Self {
			scoreboard: Scoreboard::new(AOT_PARITY_SUITE_NAME, Some(cpython_tag)),
			records:    Vec::new(),
		}
	}

	pub fn scoreboard(&self) -> &Scoreboard {
		&self.scoreboard
	}

	fn push(&mut self, record: AotParityRecord) {
		self.scoreboard.push(
			record.module.clone(),
			record.status.scoreboard_status(),
			record.detail.clone(),
		);
		self.records.push(record);
	}

	fn status_count(&self, status: AotParityStatus) -> usize {
		self
			.records
			.iter()
			.filter(|record| record.status == status)
			.count()
	}

	fn refusal_buckets(&self) -> Vec<(String, Vec<String>)> {
		let mut buckets = BTreeMap::<String, Vec<String>>::new();
		for record in &self.records {
			if record.status == AotParityStatus::Refused {
				let message = record
					.detail
					.as_deref()
					.unwrap_or("AoT compiler refused")
					.to_owned();
				buckets
					.entry(message)
					.or_default()
					.push(record.module.clone());
			}
		}

		let mut buckets = buckets.into_iter().collect::<Vec<_>>();
		for (_, modules) in &mut buckets {
			modules.sort();
		}
		buckets.sort_by(|(left_message, left_modules), (right_message, right_modules)| {
			right_modules
				.len()
				.cmp(&left_modules.len())
				.then_with(|| left_message.cmp(right_message))
		});
		buckets
	}

	pub fn to_json(&self) -> String {
		let mut json = String::new();
		json.push_str("{\n");
		write!(json, "  \"suite\": \"{}\"", escape_json(&self.scoreboard.suite))
			.expect("write to String cannot fail");
		if let Some(tag) = &self.scoreboard.cpython_tag {
			write!(json, ",\n  \"cpython_tag\": \"{}\"", escape_json(tag))
				.expect("write to String cannot fail");
		}
		if let Some(version) = &self.scoreboard.cpython_version {
			write!(json, ",\n  \"cpython_version\": \"{}\"", escape_json(version))
				.expect("write to String cannot fail");
		}
		json.push_str(",\n  \"results_file\": \"");
		json.push_str(AOT_PARITY_RESULTS_FILE);
		json.push_str("\",\n  \"summary\": {\n");
		write!(
			json,
			"    \"aot-pass\": {},\n    \"aot-fail\": {},\n    \"aot-refused\": {},\n    \
			 \"aot-error\": {}\n",
			self.status_count(AotParityStatus::Pass),
			self.status_count(AotParityStatus::Fail),
			self.status_count(AotParityStatus::Refused),
			self.status_count(AotParityStatus::Error),
		)
		.expect("write to String cannot fail");
		json.push_str("  },\n  \"refusal_buckets\": [");
		let refusal_buckets = self.refusal_buckets();
		if !refusal_buckets.is_empty() {
			json.push('\n');
		}
		for (index, (message, modules)) in refusal_buckets.iter().enumerate() {
			let comma = if index + 1 == refusal_buckets.len() {
				""
			} else {
				","
			};
			write!(
				json,
				"    {{ \"message\": \"{}\", \"count\": {}, \"modules\": [",
				escape_json(message),
				modules.len(),
			)
			.expect("write to String cannot fail");
			for (module_index, module) in modules.iter().enumerate() {
				let module_comma = if module_index + 1 == modules.len() {
					""
				} else {
					", "
				};
				write!(json, "\"{}\"{module_comma}", escape_json(module))
					.expect("write to String cannot fail");
			}
			write!(json, "] }}{comma}\n").expect("write to String cannot fail");
		}
		json.push_str("  ],\n  \"records\": [");
		if !self.records.is_empty() {
			json.push('\n');
		}
		for (index, record) in self.records.iter().enumerate() {
			let comma = if index + 1 == self.records.len() {
				""
			} else {
				","
			};
			write!(
				json,
				"    {{ \"module\": \"{}\", \"status\": \"{}\"",
				escape_json(&record.module),
				record.status.as_str(),
			)
			.expect("write to String cannot fail");
			if let Some(detail) = &record.detail {
				write!(json, ", \"detail\": \"{}\"", escape_json(detail))
					.expect("write to String cannot fail");
			}
			write!(json, " }}{comma}\n").expect("write to String cannot fail");
		}
		json.push_str("  ]\n}\n");
		json
	}
}

pub fn run_aot_suite(root: &Path, requested_modules: &[PathBuf]) -> Result<Scoreboard> {
	let modules = aot_modules(root, requested_modules);
	let mut scoreboard = Scoreboard::new(AOT_SUBSET_SUITE_NAME, Some(suite::cpython_revision(root)));

	if modules.is_empty() {
		return Ok(scoreboard);
	}

	let Some(cpython_version) = suite::python314_version()? else {
		for (label, _) in modules {
			scoreboard.push(
				label,
				Status::Unsupported,
				Some("python3.14 reference interpreter is not available".to_owned()),
			);
		}
		return Ok(scoreboard);
	};
	scoreboard.cpython_version = Some(cpython_version);

	let pon_binary = suite::ensure_pon(root)?;
	ensure_aot_runtime_archive(root)?;
	let run_dir = aot_run_dir(root)?;
	let timeout = aot_timeout();

	for (index, (label, script)) in modules.into_iter().enumerate() {
		let Some(script) = script else {
			scoreboard.push(
				label,
				Status::Unsupported,
				Some("AoT subset script is not present".to_owned()),
			);
			continue;
		};

		let reference = match suite::run_python314(root, &script) {
			Ok(reference) => reference,
			Err(error) => {
				scoreboard.push(
					label,
					Status::Fail,
					Some(format!("failed to run python3.14: {error:#}")),
				);
				continue;
			},
		};
		let jit = match suite::run_pon(root, &pon_binary, &script) {
			Ok(jit) => jit,
			Err(error) => {
				scoreboard.push(label, Status::Fail, Some(format!("failed to run pon run: {error:#}")));
				continue;
			},
		};

		let exe =
			run_dir.join(format!("{}-{}{}", index, safe_exe_stem(&label), env::consts::EXE_SUFFIX));
		let build = match run_build(root, &pon_binary, &script, &exe, timeout, false)
			.with_context(|| format!("failed to spawn pon build for `{}`", script.display()))?
		{
			AotRun::Completed(build) => build,
			AotRun::TimedOut => {
				scoreboard.push(
					label,
					Status::Fail,
					Some(format!("pon build timed out after {}s", timeout.as_secs())),
				);
				continue;
			},
		};
		if build.exit != 0 {
			scoreboard.push(label, Status::Fail, Some(build_failure_report(&exe, &build)));
			continue;
		}
		if !exe.is_file() {
			scoreboard.push(
				label,
				Status::Fail,
				Some(format!("pon build succeeded but `{}` was not created", exe.display())),
			);
			continue;
		}

		let aot = match run_executable_without_pon(root, &exe, timeout) {
			Ok(AotRun::Completed(aot)) => aot,
			Ok(AotRun::TimedOut) => {
				scoreboard.push(
					label,
					Status::Fail,
					Some(format!("AoT executable timed out after {}s", timeout.as_secs())),
				);
				continue;
			},
			Err(error) => {
				scoreboard.push(
					label,
					Status::Fail,
					Some(format!("failed to run AoT executable without pon on PATH: {error:#}")),
				);
				continue;
			},
		};

		let mut reports = Vec::new();
		if jit != reference {
			reports.push(diff_report(&label, "pon run", &jit, "python3.14", &reference));
		}
		if aot != reference {
			reports.push(diff_report(&label, "AoT executable", &aot, "python3.14", &reference));
		}
		if aot != jit {
			reports.push(diff_report(&label, "AoT executable", &aot, "pon run", &jit));
		}

		if reports.is_empty() {
			scoreboard.push(label, Status::Pass, None);
		} else {
			scoreboard.push(label, Status::Fail, Some(reports.join("\n")));
		}
	}

	Ok(scoreboard)
}

pub fn check_floor(scoreboard: &Scoreboard) -> ratchet::FloorCheck {
	let floor = ratchet::Floor {
		cpython_tag:          suite::CPYTHON_TAG.to_owned(),
		cpython_runtime_line: suite::CPYTHON_RUNTIME_LINE.to_owned(),
		passing_modules:      AOT_FLOOR_MODULES
			.iter()
			.map(|module| (*module).to_owned())
			.collect(),
		min_pass_count:       AOT_MIN_PASS_COUNT,
	};
	ratchet::check_floor(&floor, scoreboard)
}

pub fn run_aot_parity_suite(root: &Path, requested_modules: &[PathBuf]) -> Result<AotParityReport> {
	let modules = aot_parity_modules(root, requested_modules)?;
	let mut report = AotParityReport::new(suite::cpython_revision(root));

	if modules.is_empty() {
		return Ok(report);
	}

	let cpython_version = suite::python314_version()?;
	report.scoreboard.cpython_version = cpython_version.clone();
	let python_available = cpython_version.is_some();
	let pon_binary = suite::ensure_pon(root)?;
	ensure_aot_runtime_archive(root)?;
	let run_dir = aot_run_dir(root)?;
	let timeout = aot_timeout();

	for (index, (label, script)) in modules.into_iter().enumerate() {
		let record = classify_aot_parity_module(
			root,
			&pon_binary,
			&run_dir,
			index,
			label,
			script,
			python_available,
			timeout,
		);
		report.push(sanitize_aot_record(root, record));
	}

	Ok(report)
}

pub fn write_aot_parity_results(root: &Path, report: &AotParityReport) -> Result<()> {
	let path = root.join(AOT_PARITY_RESULTS_FILE);
	fs::write(&path, report.to_json())
		.with_context(|| format!("failed to write `{}`", path.display()))
}

fn sanitize_aot_record(root: &Path, mut record: AotParityRecord) -> AotParityRecord {
	let root = root.to_string_lossy();
	if let Some(detail) = record.detail.as_mut() {
		*detail = detail.replace(root.as_ref(), "<repo>");
	}
	record
}

fn aot_parity_modules(
	root: &Path,
	requested_modules: &[PathBuf],
) -> Result<Vec<(String, Option<PathBuf>)>> {
	if requested_modules.is_empty() {
		return Ok(suite::cpython_manifest_modules(root)?
			.into_iter()
			.map(|module| resolve_aot_module(root, &module))
			.collect());
	}
	Ok(requested_modules
		.iter()
		.map(|module| resolve_aot_module(root, module))
		.collect())
}

fn classify_aot_parity_module(
	root: &Path,
	pon_binary: &Path,
	run_dir: &Path,
	index: usize,
	label: String,
	script: Option<PathBuf>,
	python_available: bool,
	timeout: Duration,
) -> AotParityRecord {
	let Some(script) = script else {
		return AotParityRecord::new(
			label,
			AotParityStatus::Error,
			Some("manifest entry is not present".to_owned()),
		);
	};

	if !python_available {
		return AotParityRecord::new(
			label,
			AotParityStatus::Error,
			Some("python3.14 reference interpreter is not available".to_owned()),
		);
	}

	let reference = match suite::run_python314(root, &script) {
		Ok(reference) => reference,
		Err(error) => {
			return AotParityRecord::new(
				label,
				AotParityStatus::Error,
				Some(format!("failed to run python3.14: {error:#}")),
			);
		},
	};

	let exe =
		run_dir.join(format!("{}-{}{}", index, safe_exe_stem(&label), env::consts::EXE_SUFFIX));
	let build = match run_build(root, pon_binary, &script, &exe, timeout, false) {
		Ok(AotRun::Completed(build)) => build,
		Ok(AotRun::TimedOut) => {
			return AotParityRecord::new(
				label,
				AotParityStatus::Error,
				Some(format!("pon build timed out after {}s", timeout.as_secs())),
			);
		},
		Err(error) => {
			return AotParityRecord::new(
				label,
				AotParityStatus::Error,
				Some(format!("failed to spawn pon build: {error:#}")),
			);
		},
	};
	if build.exit != 0 {
		if suite::is_unsupported_pon_output(build.exit, &build.stderr) {
			return AotParityRecord::new(
				label,
				AotParityStatus::Refused,
				Some(refusal_message(&build)),
			);
		}
		return AotParityRecord::new(
			label,
			AotParityStatus::Error,
			Some(build_failure_report(&exe, &build)),
		);
	}
	if !exe.is_file() {
		return AotParityRecord::new(
			label,
			AotParityStatus::Error,
			Some(format!("pon build succeeded but `{}` was not created", exe.display())),
		);
	}

	let aot = match run_executable_without_pon(root, &exe, timeout) {
		Ok(AotRun::Completed(aot)) => aot,
		Ok(AotRun::TimedOut) => {
			return AotParityRecord::new(
				label,
				AotParityStatus::Fail,
				Some(format!("AoT executable timed out after {}s", timeout.as_secs())),
			);
		},
		Err(error) => {
			return AotParityRecord::new(
				label,
				AotParityStatus::Error,
				Some(format!("failed to run AoT executable without pon on PATH: {error:#}")),
			);
		},
	};

	if is_runtime_panic(&aot) {
		let detail = diff_report(&label, "AoT executable", &aot, "python3.14", &reference);
		return AotParityRecord::new(
			label.clone(),
			AotParityStatus::Error,
			Some(append_reachability_warnings(&detail, &build.stderr, &aot.stderr)),
		);
	}
	if let Some(detail) = dynamic_loader_refusal(&aot) {
		return AotParityRecord::new(label, AotParityStatus::Refused, Some(detail));
	}

	if aot == reference {
		AotParityRecord::new(label, AotParityStatus::Pass, None)
	} else {
		let detail = diff_report(&label, "AoT executable", &aot, "python3.14", &reference);
		AotParityRecord::new(
			label.clone(),
			AotParityStatus::Fail,
			Some(append_reachability_warnings(&detail, &build.stderr, &aot.stderr)),
		)
	}
}

fn dynamic_loader_refusal(result: &RunResult) -> Option<String> {
	let stderr = String::from_utf8_lossy(&result.stderr);
	(result.exit != 0 && stderr.contains("requires the host JIT loader")).then(|| {
		"default static AoT does not include the dynamic source-module loader; rebuild with \
		 --allow-dynamic to embed it"
			.to_owned()
	})
}

fn append_reachability_warnings(
	detail: &str,
	build_stderr: &[u8],
	runtime_stderr: &[u8],
) -> String {
	let missing_modules = String::from_utf8_lossy(runtime_stderr)
		.split("module '")
		.skip(1)
		.filter_map(|part| part.split_once('\'').map(|(name, _)| name.to_owned()))
		.collect::<Vec<_>>();
	let build_stderr = String::from_utf8_lossy(build_stderr);
	let warnings = build_stderr
		.lines()
		.filter(|line| line.contains("warning: not embedding runtime-root module"))
		.filter(|line| {
			missing_modules
				.iter()
				.any(|name| line.contains(&format!("`{name}`")))
		})
		.map(str::trim)
		.collect::<Vec<_>>();
	if warnings.is_empty() {
		detail.to_owned()
	} else {
		format!("{detail}\n  build reachability warnings:\n    {}", warnings.join("\n    "))
	}
}

fn refusal_message(build: &RunResult) -> String {
	String::from_utf8_lossy(&build.stderr)
		.lines()
		.find(|line| line.to_ascii_lowercase().contains("unsupported"))
		.map(str::trim)
		.filter(|line| !line.is_empty())
		.map(str::to_owned)
		.unwrap_or_else(|| "AoT compiler refused".to_owned())
}

fn is_runtime_panic(result: &RunResult) -> bool {
	let stderr = String::from_utf8_lossy(&result.stderr).to_ascii_lowercase();
	stderr.contains("panicked at") || (stderr.contains("thread '") && stderr.contains("panicked"))
}

fn aot_modules(root: &Path, requested_modules: &[PathBuf]) -> Vec<(String, Option<PathBuf>)> {
	if requested_modules.is_empty() {
		return AOT_SUBSET
			.iter()
			.map(|module| resolve_aot_module(root, Path::new(module)))
			.collect();
	}
	requested_modules
		.iter()
		.map(|module| resolve_aot_module(root, module))
		.collect()
}

fn resolve_aot_module(root: &Path, module: &Path) -> (String, Option<PathBuf>) {
	if module.is_absolute() {
		return (suite::display_path(root, module), module.is_file().then(|| module.to_path_buf()));
	}

	let workspace_candidate = root.join(module);
	if workspace_candidate.is_file() {
		return (suite::normalize_path(module), Some(workspace_candidate));
	}

	if module.extension().is_none() {
		let cpython_test = PathBuf::from("Lib")
			.join("test")
			.join(format!("{}.py", module.to_string_lossy()));
		return suite::resolve_cpython_module(root, &cpython_test);
	}

	suite::resolve_cpython_module(root, module)
}

fn aot_run_dir(root: &Path) -> Result<PathBuf> {
	let dir = root
		.join("target")
		.join("pon-conformance-aot")
		.join(std::process::id().to_string());
	if dir.exists() {
		fs::remove_dir_all(&dir).with_context(|| format!("failed to clear `{}`", dir.display()))?;
	}
	fs::create_dir_all(&dir).with_context(|| format!("failed to create `{}`", dir.display()))?;
	Ok(dir)
}

fn ensure_aot_runtime_archive(root: &Path) -> Result<()> {
	let output = Command::new("cargo")
		.args(["build", "--quiet", "-p", "pon-runtime"])
		.current_dir(root)
		.output()
		.context("failed to spawn cargo build for AoT runtime archives")?;
	if !output.status.success() {
		anyhow::bail!(
			"failed to build AoT runtime archives\nstdout={:?}\nstderr={:?}",
			String::from_utf8_lossy(&output.stdout),
			String::from_utf8_lossy(&output.stderr),
		);
	}
	Ok(())
}

#[cfg(test)]
fn ensure_dynamic_aot_runtime_archive(root: &Path) -> Result<()> {
	let output = Command::new("cargo")
		.args(["build", "--quiet", "-p", "pon-aot-dynamic"])
		.current_dir(root)
		.output()
		.context("failed to spawn cargo build for dynamic AoT runtime archive")?;
	if !output.status.success() {
		anyhow::bail!(
			"failed to build dynamic AoT runtime archive\nstdout={:?}\nstderr={:?}",
			String::from_utf8_lossy(&output.stdout),
			String::from_utf8_lossy(&output.stderr),
		);
	}
	Ok(())
}

/// Outcome of a wall-clock-bounded aot-suite subprocess (`run_bounded`).
enum AotRun {
	Completed(RunResult),
	TimedOut,
}

/// Wall-clock cap applied to each `pon build` and AoT-executable subprocess:
/// `PON_AOT_TIMEOUT_SECS` (positive integer seconds) or 60s. Pin J0.7 §2
/// reserves the `--timeout` flag for `--suite cpython-full`, so the aot
/// suites take their cap from the environment instead of the CLI.
fn aot_timeout() -> Duration {
	timeout_from(env::var("PON_AOT_TIMEOUT_SECS").ok().as_deref())
}

fn timeout_from(value: Option<&str>) -> Duration {
	let secs = value
		.and_then(|value| value.trim().parse::<u64>().ok())
		.filter(|secs| *secs > 0)
		.unwrap_or(AOT_DEFAULT_TIMEOUT_SECS);
	Duration::from_secs(secs)
}

/// Runs `command` under the cpython-full supervision machinery (process-group
/// isolation + SIGKILL past `timeout`, `full.rs` pin §5.2). A timeout is a
/// distinct outcome; the exit-code mapping matches `suite::run_command`
/// (signal deaths surface as exit 1).
fn run_bounded(command: &mut Command, timeout: Duration) -> Result<AotRun> {
	full::apply_unix_isolation(command, timeout);
	match full::run_with_timeout(command, timeout).context("failed to spawn process")? {
		full::RunOutcome::TimedOut => Ok(AotRun::TimedOut),
		full::RunOutcome::Completed(side) => Ok(AotRun::Completed(RunResult {
			stdout: side.stdout,
			stderr: side.stderr,
			exit:   side.exit.unwrap_or(1),
		})),
	}
}

fn run_build(
	root: &Path,
	pon_binary: &Path,
	script: &Path,
	exe: &Path,
	timeout: Duration,
	allow_dynamic: bool,
) -> Result<AotRun> {
	let mut command = Command::new(pon_binary);
	command.arg("build").arg(script);
	if allow_dynamic {
		command.arg("--allow-dynamic");
	}
	command.arg("-o").arg(exe).current_dir(root);
	run_bounded(&mut command, timeout)
}

fn run_executable_without_pon(root: &Path, exe: &Path, timeout: Duration) -> Result<AotRun> {
	run_executable_with_ponpath(root, exe, None, timeout)
}

fn run_executable_with_ponpath(
	root: &Path,
	exe: &Path,
	ponpath: Option<&Path>,
	timeout: Duration,
) -> Result<AotRun> {
	let mut command = Command::new(exe);
	command
		.env_clear()
		.env("PATH", "/usr/bin:/bin")
		.current_dir(root);
	if let Some(ponpath) = ponpath {
		command.env("PONPATH", ponpath);
	}
	if let Some(home) = env::var_os("HOME") {
		command.env("HOME", home);
	}
	run_bounded(&mut command, timeout)
}

fn build_failure_report(exe: &Path, build: &RunResult) -> String {
	format!(
		"pon build failed for output `{}`: exit={} stdout={:?} stderr={:?}",
		exe.display(),
		build.exit,
		String::from_utf8_lossy(&build.stdout),
		String::from_utf8_lossy(&build.stderr),
	)
}

fn diff_report(
	path: &str,
	actual_label: &str,
	actual: &RunResult,
	expected_label: &str,
	expected: &RunResult,
) -> String {
	format!(
		"FAIL {path}\n  {actual_label}: exit={} stdout={:?} stderr={:?}\n  {expected_label}: \
		 exit={} stdout={:?} stderr={:?}",
		actual.exit,
		String::from_utf8_lossy(&actual.stdout),
		String::from_utf8_lossy(&actual.stderr),
		expected.exit,
		String::from_utf8_lossy(&expected.stdout),
		String::from_utf8_lossy(&expected.stderr),
	)
}

fn safe_exe_stem(label: &str) -> String {
	let stem = label
		.chars()
		.map(|character| {
			if character.is_ascii_alphanumeric() {
				character
			} else {
				'-'
			}
		})
		.collect::<String>()
		.trim_matches('-')
		.to_owned();
	if stem.is_empty() {
		"script".to_owned()
	} else {
		stem
	}
}

fn escape_json(value: &str) -> String {
	let mut escaped = String::new();
	for character in value.chars() {
		match character {
			'"' => escaped.push_str("\\\""),
			'\\' => escaped.push_str("\\\\"),
			'\n' => escaped.push_str("\\n"),
			'\r' => escaped.push_str("\\r"),
			'\t' => escaped.push_str("\\t"),
			character if character.is_control() => {
				write!(escaped, "\\u{:04x}", character as u32).expect("write to String cannot fail");
			},
			character => escaped.push(character),
		}
	}
	escaped
}

#[cfg(test)]
mod tests {
	use std::{
		io,
		path::{Path, PathBuf},
		sync::atomic::{AtomicU64, Ordering},
	};

	use super::*;

	const NO_CLASS_HELLO: &str = r#"
def add(a, b):
    return a + b

print("hello, world")
print(add(2, 3))
"#;

	#[test]
	fn no_class_module_executes_aot_body_not_build_class() {
		let root = suite::workspace_root();
		let fixture_dir = TempDir::new("pon-conformance-aot-no-class");
		let script = fixture_dir.path().join("hello_no_class.py");
		std::fs::write(&script, NO_CLASS_HELLO).expect("write no-class AoT fixture");

		let exe = fixture_dir
			.path()
			.join(format!("hello_no_class{}", std::env::consts::EXE_SUFFIX));
		let pon_binary = suite::ensure_pon(&root).expect("build pon for AoT regression");
		ensure_aot_runtime_archive(&root).expect("build AoT runtime archive");

		let build = match run_build(&root, &pon_binary, &script, &exe, aot_timeout(), false)
			.expect("spawn pon build")
		{
			AotRun::Completed(build) => build,
			AotRun::TimedOut => panic!("pon build timed out"),
		};
		assert_eq!(
			build.exit,
			0,
			"no-class AoT build failed: stdout={} stderr={}",
			String::from_utf8_lossy(&build.stdout),
			String::from_utf8_lossy(&build.stderr)
		);
		assert!(exe.is_file(), "pon build did not create {}", exe.display());

		let aot = match run_executable_without_pon(&root, &exe, aot_timeout())
			.expect("run no-class AoT executable")
		{
			AotRun::Completed(aot) => aot,
			AotRun::TimedOut => panic!("no-class AoT executable timed out"),
		};
		let stderr = String::from_utf8_lossy(&aot.stderr);
		assert!(
			!stderr.contains("__build_class__"),
			"no-class AoT module main must not invoke __build_class__; stderr={stderr}"
		);
		assert_eq!(
			aot.exit,
			0,
			"no-class AoT executable failed: stdout={} stderr={stderr}",
			String::from_utf8_lossy(&aot.stdout)
		);
		assert_eq!(aot.stdout.as_slice(), b"hello, world\n5\n");
		assert_eq!(aot.stderr.as_slice(), b"");
	}

	#[test]
	fn dynamic_aot_loads_source_modules_created_at_runtime() {
		let root = suite::workspace_root();
		let fixture_dir = TempDir::new("pon-conformance-aot-dynamic-import");
		let script = root.join("pon-conformance/corpus/cpython/relative_import_function_scope.py");
		let exe = fixture_dir
			.path()
			.join(format!("relative_import_function_scope{}", std::env::consts::EXE_SUFFIX));
		let pon_binary = suite::ensure_pon(&root).expect("build pon for dynamic AoT regression");
		ensure_dynamic_aot_runtime_archive(&root).expect("build dynamic AoT runtime archive");

		let build = match run_build(&root, &pon_binary, &script, &exe, aot_timeout(), true)
			.expect("spawn dynamic pon build")
		{
			AotRun::Completed(build) => build,
			AotRun::TimedOut => panic!("dynamic pon build timed out"),
		};
		assert_eq!(
			build.exit,
			0,
			"dynamic AoT build failed: stdout={} stderr={}",
			String::from_utf8_lossy(&build.stdout),
			String::from_utf8_lossy(&build.stderr)
		);

		let aot = match run_executable_without_pon(&root, &exe, aot_timeout())
			.expect("run dynamic AoT executable")
		{
			AotRun::Completed(aot) => aot,
			AotRun::TimedOut => panic!("dynamic AoT executable timed out"),
		};
		let cpython = suite::run_python314(&root, &script).expect("run CPython reference");
		assert_eq!(aot.exit, cpython.exit, "dynamic AoT exit differs from CPython");
		assert_eq!(aot.stdout, cpython.stdout, "dynamic AoT stdout differs from CPython");
		assert_eq!(aot.stderr, cpython.stderr, "dynamic AoT stderr differs from CPython");
	}

	#[test]
	fn dynamic_aot_executes_dynamic_code_refused_by_default() {
		let root = suite::workspace_root();
		let fixture_dir = TempDir::new("pon-conformance-aot-dynamic-code");
		let pon_binary = suite::ensure_pon(&root).expect("build pon for dynamic AoT cases");
		ensure_dynamic_aot_runtime_archive(&root).expect("build dynamic AoT runtime archive");
		let import_root = root.join("pon-conformance/corpus/cpython");

		for name in ["dynexec", "exec_into_module_dict", "kwargs_recordless"] {
			let script = import_root.join(format!("{name}.py"));
			let exe = fixture_dir
				.path()
				.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
			let build = match run_build(&root, &pon_binary, &script, &exe, aot_timeout(), true)
				.expect("spawn dynamic pon build")
			{
				AotRun::Completed(build) => build,
				AotRun::TimedOut => panic!("dynamic pon build timed out for {name}"),
			};
			assert_eq!(
				build.exit,
				0,
				"dynamic AoT build failed for {name}: stdout={} stderr={}",
				String::from_utf8_lossy(&build.stdout),
				String::from_utf8_lossy(&build.stderr)
			);

			let aot = match run_executable_with_ponpath(&root, &exe, Some(&import_root), aot_timeout())
				.expect("run dynamic AoT executable")
			{
				AotRun::Completed(aot) => aot,
				AotRun::TimedOut => panic!("dynamic AoT executable timed out for {name}"),
			};
			let cpython = suite::run_python314(&root, &script).expect("run CPython reference");
			assert_eq!(aot.exit, cpython.exit, "dynamic AoT exit differs for {name}");
			assert_eq!(aot.stdout, cpython.stdout, "dynamic AoT stdout differs for {name}");
			assert_eq!(aot.stderr, cpython.stderr, "dynamic AoT stderr differs for {name}");
		}
	}

	#[test]
	fn run_bounded_kills_hung_subprocess_at_deadline() {
		let mut command = Command::new("/bin/sleep");
		command.arg("30");
		let outcome = run_bounded(&mut command, Duration::from_secs(1)).expect("spawn sleep");
		assert!(matches!(outcome, AotRun::TimedOut), "sleep 30 must hit the 1s deadline");
	}

	#[test]
	fn run_bounded_passes_through_fast_subprocess() {
		let mut command = Command::new("/bin/echo");
		command.arg("bounded");
		match run_bounded(&mut command, Duration::from_secs(60)).expect("spawn echo") {
			AotRun::Completed(result) => {
				assert_eq!(result.exit, 0);
				assert_eq!(result.stdout.as_slice(), b"bounded\n");
			},
			AotRun::TimedOut => panic!("echo must not time out"),
		}
	}

	#[test]
	fn timeout_env_parsing_defaults_and_overrides() {
		assert_eq!(timeout_from(None), Duration::from_secs(AOT_DEFAULT_TIMEOUT_SECS));
		assert_eq!(timeout_from(Some("5")), Duration::from_secs(5));
		assert_eq!(timeout_from(Some(" 90 ")), Duration::from_secs(90));
		assert_eq!(timeout_from(Some("0")), Duration::from_secs(AOT_DEFAULT_TIMEOUT_SECS));
		assert_eq!(timeout_from(Some("junk")), Duration::from_secs(AOT_DEFAULT_TIMEOUT_SECS));
	}

	#[test]
	fn aot_report_details_are_portable_and_keep_relevant_reachability_warnings() {
		let root = Path::new("/workspace/pon");
		let record = AotParityRecord::new(
			"corpus/example.py".to_owned(),
			AotParityStatus::Fail,
			Some("warning at /workspace/pon/pon-conformance/corpus/example.py".to_owned()),
		);
		let record = sanitize_aot_record(root, record);
		assert_eq!(
			record.detail.as_deref(),
			Some("warning at <repo>/pon-conformance/corpus/example.py")
		);

		let detail = append_reachability_warnings(
			"AoT executable failed importing inspect",
			b"pon: warning: not embedding runtime-root module `inspect` (unsupported)\n\
			  pon: warning: not embedding runtime-root module `importlib` (unsupported)\n",
			b"ImportError: embedded module 'inspect' returned NULL\n",
		);
		assert!(detail.contains("not embedding runtime-root module `inspect`"));
		assert!(!detail.contains("runtime-root module `importlib`"));
	}

	struct TempDir {
		path: PathBuf,
	}

	impl TempDir {
		fn new(prefix: &str) -> Self {
			static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

			for _ in 0..1000 {
				let suffix = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
				let path =
					std::env::temp_dir().join(format!("{prefix}-{}-{suffix}", std::process::id()));

				match std::fs::create_dir(&path) {
					Ok(()) => return Self { path },
					Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
					Err(err) => panic!("create test fixture directory {path:?}: {err}"),
				}
			}

			panic!("could not create a unique temporary directory for {prefix}");
		}

		fn path(&self) -> &Path {
			&self.path
		}
	}

	impl Drop for TempDir {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.path);
		}
	}

	#[test]
	fn runtime_source_loader_requirement_is_classified_as_refusal() {
		let refused = RunResult {
			stdout: Vec::new(),
			stderr: b"ImportError: pure-Python module 'pkg.mod' requires the host JIT loader\n"
				.to_vec(),
			exit:   1,
		};
		assert!(dynamic_loader_refusal(&refused).is_some());

		let unrelated =
			RunResult { stderr: b"ImportError: No module named 'pkg'\n".to_vec(), ..refused.clone() };
		assert!(dynamic_loader_refusal(&unrelated).is_none());

		let successful = RunResult { exit: 0, ..refused };
		assert!(dynamic_loader_refusal(&successful).is_none());
	}
}
