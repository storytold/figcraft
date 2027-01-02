# FigCraft nightlies on Windows, Linux and macOS

The unsigned producer (`nightly.yml`) runs daily at 02:30 UTC on `main` or by manual dispatch.
When a scheduled producer succeeds on its first attempt, `nightly-dispatch.yml` sends its run ID
and attempt to `nightly-sign.yml` on the protected `nightly-signer` branch. The signer validates
the request independently. A reviewed manual actor must dispatch the signer for manual builds or reruns.

The installed policy [`.github/nightly-signing-policy.json`](../.github/nightly-signing-policy.json) is the v3 policy
for FigCraft. `producer_workflow_id` is the registered `nightly.yml` workflow id, read with:

```bash
gh api repos/storytold/figcraft/actions/workflows/nightly.yml --jq .id
```

**Shared workflow trust.** Both callers use the mutable `storytold/craft-common-actions`
branch `@main`, with `tooling-revision: main` in the callers and matching references in the
policy. The unsigned producer forwards no signing secrets. Its isolated attester receives
OIDC and attestation permissions, while compilation has only read access. The signer forwards
the named Apple, Azure and Linux signing secrets to `nightly-release.yml@main`. A change on
shared `main` can therefore change the code receiving these secrets without any change to
FigCraft's protected branch.

At branch advance and again before **each** signer dispatch, including automatic dispatches,
resolve and record the shared revision. Review every intervening shared `main` commit that
affects the signer before it can run. Include both reusable workflows, their nested workflows
and actions, and every script, configuration file or other input that can affect code running
with signing credentials. Inspect the producer path before building, too.

```bash
gh api repos/storytold/craft-common-actions/commits/main --jq .sha
```

Compare the resolved SHA with the last reviewed revision. If review is incomplete, the
reference moves during review or the check cannot be made before automatic dispatch, hold
manual runs and have an authorized maintainer pause the completion dispatcher before the
scheduled run. Account for any queued work using the drain check below. Resume only after
verification. These are operator checks. The advance script cannot freeze a moving branch
or enforce the check on future runs.

For each run, set `run_id` and `attempt` to its Actions run ID and attempt number. Compare
the actual workflow SHA with the reviewed revision. If it differs or cannot be verified,
stop the rollout and investigate any signing activity.

```bash
gh api "repos/storytold/figcraft/actions/runs/$run_id/attempts/$attempt" \
  --jq '.referenced_workflows[] | [.path, .sha] | @tsv'
```

**Signer branch.** The signer runs on `refs/heads/nightly-signer`, not on the stable `release`
branch, so nightly signer files never need a stable release sync. The policy's `release_branch`
names it, the signer's guard requires it and its caller passes `app-name`. The branch only
fast-forwards to reviewed main commits, through the nightly-signer settings script's `advance` (no
queued signer run, a trust-closure scan, then the full diff of `.github/` and `packaging/`), and the
existing `release` environment must admit `nightly-signer` alongside `release` before the first
dispatch (a repository settings change, not a workflow one). The FigCraft part of the trust closure covers all of `.github/`
and `packaging/`, including `packaging/env.sh`, which `import-cert.sh` sources with the Apple keys.
On that branch only the reviewed `nightly-sign.yml` caller may reach an environment: no app workflow
binds one, nothing else calls `nightly-release.yml`, and the only caller of the shared stable
`release.yml` is `release.yml`, whose callee must carry the stable-only environment guard. The
contract tests check the in-repo part on every main PR; the settings scan also resolves the callee.
Stable releases still come only from `refs/heads/release`. History does not carry over a switch
between `release` and `nightly-signer`, so the switch happens before the first publication.

**Shared pipeline.** The shared workflows use the FigCraft row in `nightly-apps.json`.
[craft-common-actions #541](https://github.com/storytold/craft-common-actions/pull/541) adds
the Intel macOS target when requested alongside the reviewed Apple silicon bundle.

**Manual runs.** A listed manual actor dispatches `nightly.yml` on `main`. After it succeeds,
dispatch `nightly-sign.yml` on `nightly-signer` with that producer's run ID and attempt.

**Manual actors.** `bflatastic`, `dylanmtaylor`, `echelon`, `FredApps` and `skylartaylor`, in the
producer's `manual-actors` and the policy's `manual_actors`. The list mirrors the `release-managers`
team (id 19837241), leaving out `echelon-robot`; update it by PR in both places when the team changes.

**Admission timing.** Wait for CI and SonarCloud to finish on the exact candidate commit.
The signer checks the evidence for that commit.

**Platform rows.** The producer caller lists
`platforms: '["windows-x86_64","linux-x86_64","macos-aarch64","macos-x86_64"]'` on its single job: one producer
run builds every listed platform for one all-or-nothing release (one failed or skipped platform stops
that night's release), and the release-ref signer admits platforms only from the protected policy, so
there is no separate Linux or macOS caller job and the signer caller has no platform input. The two
macOS rows (Apple silicon and Intel) are separate archives signed with the same Apple team identity,
and the producer declaration lists both or neither.

## Cutover to a new platform row

The producer and protected signer must agree on the platform set. Coordinate both changes
between scheduled builds, with time to drain outstanding runs before the next 02:30 UTC start.

1. **Drain the old declaration.** Pause manual dispatches and check all three workflows.

   ```bash
   for wf in nightly.yml nightly-dispatch.yml nightly-sign.yml; do
     gh api --paginate "repos/storytold/figcraft/actions/workflows/$wf/runs?per_page=100" \
       --jq '.workflow_runs[] | select(.status != "completed") | [.path, .id, .status, .head_sha] | @tsv' \
       || exit 1
   done
   ```

   Proceed only if all pages were read successfully and the loop printed no runs.
   A completion event can still be queued before its dispatcher appears in the list. For each successful old scheduled first attempt, confirm that its dispatcher has
   finished and any signer it requested has completed. Reconcile failed or missing dispatches
   before proceeding. Finish or cancel outstanding manual work too.
2. **Land the producer change on `main`.** Keep manual runs paused. Do not dispatch the
   signer for a new-platform build until the protected policy includes the new row.
   If a scheduled build starts during this gap, stop the cutover and cancel the build before
   it can trigger automatic dispatch. If it has already finished, account for the dispatcher
   and any signer run before continuing.
3. **Repeat the drain check and advance the signer.** Confirm that `main` declares all four rows
   and the next scheduled run is clear of the cutover. The settings script's `advance` checks for
   queued signer jobs, scans the trust closure and reviews the full `.github/` and `packaging/`
   diff before fast-forwarding `nightly-signer`. Perform the **Shared workflow trust** check
   at this point and repeat it before dispatch.
4. **Verify the protected policy matches the producer** before resuming dispatches.
   For a stranded run, start a fresh producer on `main` and follow **Manual runs**.
   Never submit an old three-platform build to the four-platform signer.

## Installed policy values and their sources

| Field | Value | Source |
|---|---|---|
| `repository_id` | `1412112308` | `gh api repos/storytold/figcraft --jq .id` |
| `producer_workflow_id` | `429731005` | `gh api repos/storytold/figcraft/actions/workflows/nightly.yml` (path `.github/workflows/nightly.yml`, state `active`) |
| `producer_tooling_revision`, `signer_tooling_revision`, `producer_workflow_ref` | `main` for both revisions and `nightly-unsigned.yml@main` for the producer workflow | Shared workflow references in both callers |
| `manual_actors` / `automatic_signer_actors` | the five release managers / `github-actions[bot]` | Producer's `manual-actors` and the completion dispatcher |
| `max_age_seconds`, `max_artifact_bytes` | `86400`, `2147483648` | Go-live checklist |
| `platforms` | four rows | Storytold stable signing identities (`windows-x86_64`, `linux-x86_64`, `macos-aarch64`, `macos-x86_64`; both macOS rows use the same Apple team) |
| `candidate_policy.required_workflows` | CI (`ci.yml`, workflow `379864519`), `gate / gate (artcraft-k8s-main)` | Workflow list API and latest `main` push CI run |
| `candidate_policy.sonar` | `storytold` / `storytold_figcraft`, app `12526` | `sonar-project.properties` |
| Sonar `issue_types` / `debt` | `VULNERABILITY` / `[]` | Refresh from SonarCloud before advancing `nightly-signer` |

The candidate check refuses whenever main's unresolved vulnerability set differs from `debt`, whether
an issue is new or fixed, and whenever a required condition fails or a listed CI job is renamed. Refresh
those values and `producer_workflow_id` in the same reviewed change that `nightly-signer` is then advanced to.

## Ownership and interface

- `.github/workflows/nightly.yml` runs the scheduled and manual unsigned producer
  `FigCraft unsigned nightly` on `main`. It receives no signing secrets.
- `.github/workflows/nightly-dispatch.yml` checks completed producer events and requests
  signing only for successful first attempts of scheduled runs.
- `.github/workflows/nightly-sign.yml` accepts `workflow_dispatch` from the dispatcher or a manual actor
  on `nightly-signer`, which carries a reviewed main commit. It rejects wrong repository/event/actual
  branch, including same-name tags. Its constant whole-run concurrency (`figcraft-nightly-release`) is
  distinct from stable and cancellation is off. The caller explicitly forwards the reviewed
  signing secrets. Only the shared callee's sign jobs bind the `release` environment.
- Shared reusable entrypoints are `nightly-unsigned.yml` and `nightly-release.yml` in
  `storytold/craft-common-actions`. Both callers use `@main` and pass `tooling-revision: main`.
- The shared craft-common-actions `actions/setup-windows-signing/sign.ps1 -Required` is the Windows
  signer; this repository has no signing script of its own. Invoke it only from the
  immutable **release execution SHA** checkout, never the producer's main source or extracted archive.

## App-side entry points and the nightly profile

The producer's platform legs call these app-owned producers, each of which refuses signing material in
the compilation step:

| Platform | Producer | Signed by |
|---|---|---|
| Windows | `pwsh packaging/windows/package.ps1 -Arch x64 -Nightly -BuildOnly` (through `packaging/windows/nightly.ps1`) | the shared craft-common-actions `sign.ps1 -Required` in the release-ref signer |
| Linux | `bash packaging/linux/nightly.sh --arch x86_64` | the shared signer's detached `.asc` (`.github/nightly-linux-signing-key.asc`) |
| macOS (Apple silicon) | `bash packaging/macos/nightly.sh --arch aarch64` on a native Apple silicon Mac | `packaging/macos/nightly-sign.sh --arch aarch64`, checked by `packaging/macos/nightly-verify.sh` |
| macOS (Intel) | `bash packaging/macos/nightly.sh --arch x86_64` on a native Intel Mac | `packaging/macos/nightly-sign.sh --arch x86_64`, checked by `packaging/macos/nightly-verify.sh` |

Inputs, all required: `FIGCRAFT_BUILD_CHANNEL=nightly-v1`, `FIGCRAFT_VERSION`
(`X.Y.Z-nightly.YYYYMMDD.<run>.<attempt>.g<sha12>`), `FIGCRAFT_BUILD_SHA` (40 hex) and
`FIGCRAFT_BUILD_DATE` (the run's UTC date), with an absolute `CARGO_TARGET_DIR` and `DIST`;
`CRAFT_FONTS_DIR`/`CRAFT_FONTS_REQUIRED=1` are optional. The build script refuses a nightly without
an exact version, so the feed identity and the binary cannot disagree. `packaging/nightly-common.sh`
runs `<> --version` after the build and expects `FigCraft <version> (nightly-v1)`; the Launcher's form
`--launch-profile nightly-v1 --profile-root <dir> --version` is answered before any window opens.

**The profile.** A nightly build refuses to start without `--launch-profile nightly-v1
--profile-root <absolute dir>` and keeps every piece of user state there: preferences and recent
files, recovery copies, installed plugins and the suite's font store. It never reads or writes
`~/.config/FigCraft` (macOS: `~/Library/Application Support/FigCraft`, Windows: `%APPDATA%\FigCraft`),
a portable copy's `config/`, or the shared `craft-fonts` store; the validator refuses a root that
overlaps any stable folder, a link or an alias. The Linux formats reach it through one launcher
(`packaging/linux/nightly-launch.sh`) that every package format installs as its entry point, with the
profile at `$XDG_DATA_HOME/figcraft-nightly/profile`.

## Local regression checks

`python3 packaging/nightly-release-tests.py` verifies the nightly workflow and policy contracts locally:
- Exact context guards on `nightly.yml` and `nightly-sign.yml` (reading every `if:` form and continuation line).
- Daily 02:30 UTC producer schedule, manual dispatch triggers and completion dispatcher on `main`.
- Signer root concurrency serialization (`figcraft-nightly-release`, `cancel-in-progress: false`).
- No cache actions, cache setup options or `environment:` in the app callers. The producer passes
  no secrets and the signer forwards exactly the reviewed names without `secrets: inherit`.
- Matching `uses` and `tooling-revision` references to `main` across both callers and the installed policy.
- Exact `manual_actors` match between `nightly.yml` and `.github/nightly-signing-policy.json`, with `github-actions[bot]` as the sole automatic signer actor.
- Policy v3 schema, platform list/trust anchor shapes, required CI workflow check, and `sonar-project.properties` alignment.
- The `nightly-signer` trust-closure scan: no app workflow binds `environment:`, only
  `nightly-sign.yml` calls `nightly-release.yml@main`, and the only caller of the
  shared stable `release.yml` is `release.yml`.
