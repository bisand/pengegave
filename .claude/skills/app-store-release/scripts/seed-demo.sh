#!/bin/zsh
# Demo gifts on the local server (http://127.0.0.1:3077) for screenshots:
#   Jonas (konfirmasjon, spleis with Mari and Per og Anne), Emma (bursdag, opened),
#   Mormor (jul, "God jul, kjære mormor!", left unopened so the app can open it on camera).
# The giver signs in as demo@pengegave.test, so the app reaches the same gifts by logging in
# with that address. Usage: seed-demo.sh <server.log>. Prints the ids and tokens it made.
set -euo pipefail
LOG=$1; B=http://127.0.0.1:3077; T=$(mktemp -d); J=$T/giver.txt
curl -sf -b $J -c $J -o /dev/null $B/app
mk() { curl -sf -b $J -c $J -o /dev/null -X POST $B/app/ny "$@"; }
mk -d recipient_label=Jonas --data-urlencode "from_label=Klassen" -d amount_nok=200 -d theme=konfirmasjon \
   -d wrapping=gull -d spleis=1 -d min_nok=100 -d max_nok=500
mk -d recipient_label=Emma --data-urlencode "from_label=Tante Lise" -d amount_nok=300 -d theme=bursdag -d wrapping=prikkete
mk -d recipient_label=Mormor --data-urlencode "from_label=Ola og Kari" -d amount_nok=500 \
   --data-urlencode "message=God jul, kjære mormor!" -d theme=jul -d wrapping=klassisk
G=$(curl -sf -b $J $B/api/gifts)
get() { print -r -- "$G" | python3 -c "import json,sys;print([g['$2'] for g in json.load(sys.stdin) if g['recipient_label']=='$1'][-1])"; }
JOIN=$(get Jonas join_url)
for n in "Mari" "Per og Anne"; do
  P=$T/joiner.txt; rm -f $P
  curl -sf -b $P -c $P -o /dev/null "$JOIN"
  curl -sf -b $P -c $P -o /dev/null -X POST "$JOIN" --data-urlencode "from_label=$n" -d amount_nok=250
done
curl -s -o /dev/null -X POST $B/g/$(get Emma token)/open
curl -sf -b $J -c $J -o /dev/null -X POST $B/app/logg-inn -d email=demo@pengegave.test
sleep 1
CODE=$(sed 's/\x1b\[[0-9;]*m//g' $LOG | grep -o 'code="[A-Z0-9-]*"' | tail -1 | cut -d'"' -f2)
curl -sf -b $J -c $J -o /dev/null -X POST $B/app/logg-inn/kode -d code=$CODE
for r in Jonas Emma Mormor; do echo "$r id=$(get $r id) token=$(get $r token)"; done
