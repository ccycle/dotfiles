#!/usr/bin/env bash

static_reports_data_dir="/var/lib/static-reports"
e2e_reports_retention_days=14

prune_e2e_reports() {
  local e2e_root="${1:?data dir required}/e2e"
  [ -d "$e2e_root" ] || return 0
  find "$e2e_root" -mindepth 2 -maxdepth 2 -type d -mtime "+${e2e_reports_retention_days}" -exec rm -rf {} + 2>/dev/null || true
  find "$e2e_root" -mindepth 1 -maxdepth 1 -type d -empty -exec rmdir {} + 2>/dev/null || true
}

publish_e2e_report() {
  local repo_root="${1:?repo root required}" service="${2:?service required}"
  local html_dir="${3:?html dir required}" log_prefix="${4:?log prefix required}"
  local branch_slug report_dir
  branch_slug="$(git -C "$repo_root" rev-parse --abbrev-ref HEAD | tr '/' '-')"
  report_dir="$static_reports_data_dir/e2e/$branch_slug/$service"
  if [ -d "$html_dir" ] && mkdir -p "$report_dir" 2>/dev/null; then
    rm -rf "${report_dir:?}"/*
    cp -r "$html_dir/." "$report_dir/"
    echo "[$log_prefix] report published: https://reports.$(scutil --get LocalHostName 2>/dev/null || hostname -s).internal/e2e/${branch_slug}/${service}/" >&2
  fi
  prune_e2e_reports "$static_reports_data_dir"
}
