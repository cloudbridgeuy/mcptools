#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$SCRIPT_DIR")"

GITHUB_REPO="cloudbridgeuy/mcptools"
WORKFLOW_FILE="release.yml"
WORKFLOW_CHECK_INTERVAL=30
WORKFLOW_TIMEOUT=1800
AUTO_UPGRADE=false

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
CYAN='\033[0;36m'
BOLD='\033[1m'
NC='\033[0m'

log_info() {
	echo -e "${BLUE}INFO:${NC} $1"
}

log_success() {
	echo -e "${GREEN}SUCCESS:${NC} $1"
}

log_warning() {
	echo -e "${YELLOW}WARNING:${NC} $1"
}

log_error() {
	echo -e "${RED}ERROR:${NC} $1"
}

log_step() {
	echo -e "${CYAN}${BOLD}==>${NC} $1"
}

CURRENT_VERSION=""

# shellcheck disable=SC2317
cleanup_on_exit() {
	local exit_code=$?

	if [[ $exit_code -ne 0 && -n "$CURRENT_VERSION" ]]; then
		local version="$CURRENT_VERSION"
		CURRENT_VERSION=""
		echo
		log_warning "Script interrupted or failed. Starting cleanup..."
		cleanup_after_failure "$version" || true
	fi

	exit "$exit_code"
}

trap cleanup_on_exit EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

check_main_branch() {
	log_info "Checking current git branch..."
	local current_branch
	current_branch=$(git branch --show-current)

	if [[ "$current_branch" != "main" ]]; then
		log_error "You must be on the main branch to create a release. Current branch: $current_branch"
		exit 1
	fi
	log_info "On main branch ✓"
}

check_clean_working_dir() {
	log_info "Checking working directory status..."
	if [[ -n $(git status --porcelain) ]]; then
		log_error "Working directory is not clean. Please commit or stash your changes."
		git status --short
		exit 1
	fi
	log_info "Working directory is clean ✓"
}

check_gh_cli() {
	log_info "Checking GitHub CLI availability..."
	if ! command -v gh >/dev/null 2>&1; then
		log_error "GitHub CLI (gh) is required but not installed."
		log_info "Install it from: https://cli.github.com/"
		exit 1
	fi
	log_info "GitHub CLI found"

	log_info "Checking GitHub CLI authentication..."
	if ! timeout 10 gh auth status >/dev/null 2>&1; then
		log_error "GitHub CLI is not authenticated or authentication check timed out."
		log_info "Run: gh auth login"
		exit 1
	fi
	log_info "GitHub CLI authenticated successfully"
}

run_xtask() {
	cargo run --quiet --locked --package xtask --bin xtask -- "$@"
}

cleanup_tag() {
	local tag="$1"
	local cleanup_remote="${2:-true}"

	log_warning "Cleaning up tag: $tag"

	if git tag -l | grep -q "^${tag}$"; then
		log_info "Removing local tag: $tag"
		git tag -d "$tag" || log_warning "Failed to remove local tag: $tag"
	fi

	if [[ "$cleanup_remote" == "true" ]]; then
		log_info "Checking if remote tag exists: $tag"
		if git ls-remote --tags origin | grep -q "refs/tags/${tag}$"; then
			log_info "Removing remote tag: $tag"
			git push --delete origin "$tag" || log_warning "Failed to remove remote tag: $tag"
		fi
	fi
}

latest_release_run() {
	local tag="$1"
	gh run list \
		--repo="$GITHUB_REPO" \
		--workflow="$WORKFLOW_FILE" \
		--event=push \
		--limit=20 \
		--json=databaseId,status,conclusion,headBranch \
		--jq "[.[] | select(.headBranch == \"$tag\")] | max_by(.databaseId) // empty | \"\(.databaseId) \(.status) \(.conclusion)\""
}

wait_for_workflow() {
	local tag="$1"
	local previous_run_id="$2"
	local start_time elapsed_time run_id status conclusion

	start_time=$(date +%s)
	log_step "Monitoring GitHub Actions workflow for tag: $tag"
	log_info "Workflow timeout: ${WORKFLOW_TIMEOUT}s ($((WORKFLOW_TIMEOUT / 60)) minutes)"

	while true; do
		sleep "$WORKFLOW_CHECK_INTERVAL"
		elapsed_time=$(($(date +%s) - start_time))

		if [[ $elapsed_time -gt $WORKFLOW_TIMEOUT ]]; then
			log_error "Workflow timeout after ${WORKFLOW_TIMEOUT}s"
			return 1
		fi

		run_id="" status="" conclusion=""
		read -r run_id status conclusion < <(latest_release_run "$tag" 2>/dev/null) || true

		if [[ -z "$run_id" || "$run_id" == "$previous_run_id" ]]; then
			log_info "Looking for workflow... (${elapsed_time}s elapsed)"
		elif [[ "$status" != "completed" ]]; then
			log_info "Workflow status: $status (${elapsed_time}s elapsed)"
		elif [[ "$conclusion" == "success" ]]; then
			log_success "GitHub Actions workflow completed successfully"
			return 0
		else
			log_error "GitHub Actions workflow ended with: $conclusion"
			log_error "Check workflow logs at: https://github.com/$GITHUB_REPO/actions/runs/$run_id"
			return 1
		fi
	done
}

rollback_version() {
	local version="$1"
	log_warning "Rolling back version changes..."

	git checkout HEAD -- crates/mcptools/Cargo.toml Cargo.lock || log_warning "Could not reset the version files"

	if [[ "$(git log -1 --format=%s)" != "$(bump_subject "$version")" ]]; then
		return 0
	fi
	if git merge-base --is-ancestor HEAD origin/main; then
		log_warning "The version commit is already on origin/main; keeping it"
		return 0
	fi
	git reset --keep HEAD~1 || log_warning "Could not rollback version commit"
}

bump_subject() {
	echo "chore: bump version to $1"
}

update_version() {
	local version="$1"

	log_info "Updating version to $version in crates/mcptools/Cargo.toml and Cargo.lock..."
	sed -i.bak "s/^version = \".*\"/version = \"$version\"/" crates/mcptools/Cargo.toml || return 1
	rm -f crates/mcptools/Cargo.toml.bak
	cargo check --quiet
}

create_and_push_tag() {
	local version="$1"
	local tag="v$version"
	local previous_run_id

	update_version "$version" || return 1
	run_xtask release verify-tag "$tag" || return 1

	git add crates/mcptools/Cargo.toml Cargo.lock || return 1
	if ! git diff --cached --quiet; then
		log_step "Creating git commit for version $version..."
		git commit -m "$(bump_subject "$version")" || return 1
	fi

	log_step "Creating git tag $tag..."
	git tag -a "$tag" -m "Release $version" || return 1

	previous_run_id=$(latest_release_run "$tag" | cut -d' ' -f1) || return 1

	log_step "Pushing changes and tag to origin..."
	git push origin main || return 1
	git push origin "$tag" || return 1
	log_success "Tag $tag created and pushed successfully"

	wait_for_workflow "$tag" "$previous_run_id"
}

cleanup_after_failure() {
	local version="$1"
	local tag="v$version"

	log_error "Release process failed. Starting cleanup..."

	cleanup_tag "$tag" true

	rollback_version "$version"

	log_warning "Cleanup completed. You can now fix the issues and try again."
}

retry_release() {
	local version="$1"
	local max_attempts=3
	local attempt

	CURRENT_VERSION="$version"

	for ((attempt = 1; attempt <= max_attempts; attempt++)); do
		if create_and_push_tag "$version"; then
			CURRENT_VERSION=""
			return 0
		fi

		log_error "Release attempt $attempt of $max_attempts failed."
		cleanup_after_failure "$version"

		if [[ $attempt -lt $max_attempts ]]; then
			read -p "Do you want to retry the release? (y/N): " -n 1 -r || true
			echo
			[[ $REPLY =~ ^[Yy]$ ]] || break
		fi
	done

	CURRENT_VERSION=""
	log_error "Release $version was not published."
	exit 1
}

dry_run() {
	cd "$PROJECT_ROOT"
	run_xtask release plan "$@" >/dev/null
	log_success "Dry run complete. Nothing was changed."
}

main() {
	local version

	cd "$PROJECT_ROOT"

	log_step "Running pre-release checks..."
	check_gh_cli
	check_main_branch
	check_clean_working_dir
	version=$(run_xtask release plan "$@")

	echo
	log_step "This will commit the version, push main and v$version, and wait for the release workflow."
	read -p "Are you sure you want to release version $version? (y/N): " -n 1 -r
	echo
	if [[ ! $REPLY =~ ^[Yy]$ ]]; then
		log_info "Release cancelled."
		exit 0
	fi

	retry_release "$version"

	echo
	log_success "Release $version completed successfully"
	log_info "Release available at: https://github.com/$GITHUB_REPO/releases/tag/v$version"
	upgrade_local_binary
}

upgrade_local_binary() {
	if ! command -v mcptools >/dev/null 2>&1; then
		log_info "Tip: Install mcptools to test releases with 'mcptools upgrade'"
		return 0
	fi

	if [[ "$AUTO_UPGRADE" != "true" ]]; then
		read -p "Would you like to upgrade your local mcptools binary to the new version? (y/N): " -n 1 -r || true
		echo
		if [[ ! $REPLY =~ ^[Yy]$ ]]; then
			log_info "You can upgrade later by running: mcptools upgrade"
			return 0
		fi
	fi

	mcptools upgrade || log_warning "Upgrade command failed, but the release was created successfully"
}

usage() {
	cat <<EOF
Release mcptools, with failure recovery.

Usage: $0 [version] [options]

Arguments:
  [version]          Version to release. Defaults to the minimum the commits
                     since the last release require. A higher one is accepted,
                     a lower one is refused.

Options:
  -h, --help         Show this help message
  --dry-run          Print the release plan and its problems; change nothing
  --cleanup <tag>    Clean up a failed release tag (e.g., --cleanup v1.0.0)
  --upgrade          Upgrade the local mcptools binary after the release

Examples:
  $0 --dry-run       # What would be released, and why
  $0                 # Release the computed version
  $0 3.0.0           # Release a higher version than required

The release is refused unless HEAD is on main, the working tree is clean, CI for
that exact commit succeeded, and the crate version, Cargo.lock and tag agree.
See .claude/context/release.md.
EOF
}

cleanup_command() {
	local tag="$1"

	cd "$PROJECT_ROOT"

	log_step "Cleaning up failed release: $tag"

	if [[ ! $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$ ]]; then
		log_error "Invalid tag format: $tag. Expected format: v1.0.0"
		exit 1
	fi

	local version="${tag#v}"

	echo
	log_warning "This will:"
	echo "  • Remove local tag: $tag"
	echo "  • Remove remote tag: $tag (if exists)"
	echo "  • Rollback version changes (if any)"
	echo
	read -p "Are you sure you want to cleanup $tag? (y/N): " -n 1 -r
	echo
	if [[ ! $REPLY =~ ^[Yy]$ ]]; then
		log_info "Cleanup cancelled."
		exit 0
	fi

	cleanup_after_failure "$version"
	log_success "✅ Cleanup completed for $tag"
}

VERSION=""
DRY_RUN=false
while [[ $# -gt 0 ]]; do
	case $1 in
	-h | --help)
		usage
		exit 0
		;;
	--cleanup)
		if [[ $# -lt 2 ]]; then
			log_error "Missing tag argument for --cleanup"
			usage
			exit 1
		fi
		check_gh_cli
		cleanup_command "$2"
		exit 0
		;;
	--dry-run)
		DRY_RUN=true
		shift
		;;
	--upgrade)
		AUTO_UPGRADE=true
		shift
		;;
	-*)
		log_error "Unknown option: $1"
		usage
		exit 1
		;;
	*)
		if [[ -n "$VERSION" ]]; then
			log_error "Version already specified: $VERSION"
			usage
			exit 1
		fi
		VERSION="$1"
		shift
		;;
	esac
done

if [[ "$DRY_RUN" == "true" ]]; then
	dry_run ${VERSION:+"$VERSION"}
else
	main ${VERSION:+"$VERSION"}
fi
