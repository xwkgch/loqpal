#!/usr/bin/env bash
# Read-only checks for an installed Loqpal session. Never starts a model.
set -euo pipefail
bin=${1:-"$HOME/.local/bin/loqpal"}
"$bin" --version
"$bin" validate --json | jq -e '{config:.ok,models}'
"$bin" set --json | jq -e '{server,translation,apiKeyConfigured,active}'
"$bin" doctor --json | jq -e '
    {config,runtime,slots,portOwner,proxyPortOwner,proxyLinked,sceneInstalled}
    | ., (if .config and .runtime and (.slots|length)>0 and all(.slots[]; .error==null)
      and .portOwner!="unknown" and .portOwner!="external"
      and (.proxyPortOwner==null or (.proxyLinked and (.proxyPortOwner=="managed" or .proxyPortOwner=="none")))
      then empty else error("Check the host report above") end)'
if status=$("$bin" status --json); then
    jq -e '{phase,owner,selected,running,pendingApply,degraded}' <<<"$status"
else
    echo 'Controller unavailable. Showing the saved selection.' >&2
    "$bin" status --offline --json
fi
