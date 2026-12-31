#!/usr/bin/env bash
# Prints the version of a release build as `version=0.1.2`: that of the pushed tag, or the
# highest one of all tags and Cargo.toml with its third number raised by one.
set -euo pipefail

if [[ "${GITHUB_REF_TYPE:-}" == tag ]]; then
  version="${GITHUB_REF_NAME#v}"
  if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "The tag has to look like v0.2.0" >&2
    exit 1
  fi
else
  tags=$(git ls-remote --tags --refs origin 'v*')
  base=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
  highest=$({ echo "$base"; sed -nE 's|.*refs/tags/v([0-9]+\.[0-9]+\.[0-9]+)$|\1|p' <<< "$tags"; } | sort -V | tail -n 1)
  version="${highest%.*}.$((${highest##*.} + 1))"
fi
echo "version=$version"
