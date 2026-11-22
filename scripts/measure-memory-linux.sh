#!/usr/bin/env bash
# Memory use of Ligma (or another app) and the processes it started, on
# Linux. The Linux twin of measure-memory.sh and measure-memory.ps1
#
# WebKitGTK runs each page in a WebKitWebProcess (plus a WebKitNetworkProcess
# and, with some drivers, a GPU process), all started by the app. Sizes are
# proportional set size (PSS) from /proc/<pid>/smaps_rollup: shared pages
# are split between the processes sharing them, so the total adds up
#
#   ./scripts/measure-memory-linux.sh               # Ligma
#   ./scripts/measure-memory-linux.sh -n figma      # another app, to compare
#   ./scripts/measure-memory-linux.sh -w 5          # repeat every 5 seconds
#   ./scripts/measure-memory-linux.sh -p 1234       # one instance, by PID

name=ligma
watch=0
pid=
while getopts "n:w:p:" opt; do
  case $opt in
    n) name=$OPTARG ;;
    w) watch=$OPTARG ;;
    p) pid=$OPTARG ;;
    *) exit 2 ;;
  esac
done

# The process and everything it started, children's children too
tree() {
  echo "$1"
  local child
  for child in $(cat /proc/"$1"/task/*/children 2>/dev/null); do
    tree "$child"
  done
}

measure() {
  local app=${pid:-$(pgrep -x "$name" | head -1)}
  if [[ -z $app ]]; then
    echo "No $name running."
    return
  fi
  local total=0 p kb command
  printf "%10s  %8s  %s\n" "PSS" "PID" "Process"
  for p in $(tree "$app"); do
    kb=$(awk '/^Pss:/ { print $2 }' /proc/"$p"/smaps_rollup 2>/dev/null)
    [[ -z $kb ]] && continue
    command=$(cat /proc/"$p"/comm 2>/dev/null)
    printf "%7d MB  %8d  %s\n" $((kb / 1024)) "$p" "$command"
    total=$((total + kb))
  done
  printf "%7d MB  total\n" $((total / 1024))
}

while true; do
  measure
  ((watch > 0)) || break
  sleep "$watch"
  echo
done
