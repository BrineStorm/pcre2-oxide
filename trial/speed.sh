#!/bin/bash
# speed.sh GNU BASE PCRE2 FANCY: seconds of the best of five runs, and instructions.
export LC_ALL=C.UTF-8
python3 - > app.log <<'PY'
for i in range(80000):
    s = i % 60
    if i % 10000 == 0: print(f"2024-01-15 10:30:{s:02} RAREHIT worker-{i} special marker seen")
    elif i % 100 == 0: print(f"2024-01-15 10:30:{s:02} ERROR worker-{i} connection reset")
    else: print(f"2024-01-15 10:30:{s:02} INFO  worker-{i} request handled in {i % 1000}ms")
PY
head -8000 app.log > small.log
best() { python3 - "$@" <<'PY'
import subprocess, sys, time
t = []
for _ in range(5):
    a = time.perf_counter(); subprocess.run(sys.argv[1:], stdout=open("out.txt", "wb")); t.append(time.perf_counter() - a)
print(f"{min(t)*1000:.1f}", end="")
PY
}
count() { valgrind --tool=callgrind --callgrind-out-file=/dev/null "$@" 2>&1 >/dev/null | awk '/Collected/ {printf "%.1f", $4/1e6}'; }
echo "| case | ms gnu | ms base | ms pcre2 | ms fancy | Minstr base | Minstr pcre2 | Minstr fancy |"; echo "|---|---|---|---|---|---|---|---|"
while IFS= read -r line; do
  eval "a=($line)"
  echo "| \`${line//|/\\|}\` | $(best $1 "${a[@]}" app.log) | $(best $2 "${a[@]}" app.log) | $(best $3 "${a[@]}" app.log) | $(best $4 "${a[@]}" app.log) | $(count $2 "${a[@]}" small.log) | $(count $3 "${a[@]}" small.log) | $(count $4 "${a[@]}" small.log) |"
done <<'CASES'
-cP 'NON[0-9]EXISTENT'
-cP '\d+ms'
-oP '\d+ms'
-oP 'worker-\K\d+'
-cP '(?<=worker-)\d+5\b'
-cP '^\d{4}-\d\d-\d\d .*reset$'
-ciP 'rarehit'
-cP 'ERROR|RAREHIT'
-cwP 'request'
-cP '(\d)\1ms'
-cP '[[:alpha:]]+ in 7'
-c 'NON[0-9]EXISTENT'
CASES

# One long line with many matches. The time has to double with the line.
for n in 25000 50000 100000; do
  python3 -c "print('\u00e9ab cd ' * $n)" > long.log
  for g in "$@"; do echo "long $n $(best "$g" -oP '\w+' long.log) ms"; done
done
# A search that ends at the match limit.
printf '%s\n' "$(printf 'm%.0s' $(seq 45))n" > limit.log
for g in "$@"; do echo "limit $(best "$g" -P '((m+)*)+$' limit.log) ms"; done 2>/dev/null
