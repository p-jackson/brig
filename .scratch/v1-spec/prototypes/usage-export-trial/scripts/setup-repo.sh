#!/bin/bash
# Run inside the Sandbox: a small repository with one change for the reviews to read.
set -e
mkdir -p /home/agent/workspace && cd /home/agent/workspace
git init -q -b main .
git config user.email worker@example.invalid
git config user.name "Usage export trial"
mkdir -p lib
cat > greet.sh <<'SH'
#!/bin/bash
# Prints a greeting.
echo "Hello, world"
SH
cat > lib/format.sh <<'SH'
#!/bin/bash
# Formatting helpers.
upper() { tr a-z A-Z; }
SH
printf '# greet\n\nA one-line greeter.\n' > README.md
printf '# Notes\n\n' > notes.md
git add . && git commit -q -m "Greeter"
git init -q --bare /home/agent/origin.git
git remote add origin /home/agent/origin.git
git push -q -u origin main
git remote set-head origin main
git switch -q -c name-option
cat > greet.sh <<'SH'
#!/bin/bash
# Prints a greeting. With --name, greets that name; with --shout, in capitals.
. "$(dirname "$0")/lib/format.sh"
name="world"
shout=0
while [ $# -gt 0 ]; do
  case "$1" in
    --name) name="$2"; shift 2 ;;
    --shout) shout=1; shift ;;
    *) shift ;;
  esac
done
message=$(eval "echo Hello, $name")
[ "$shout" = 1 ] && message=$(echo "$message" | upper)
echo "$message"
SH
git commit -q -am "Add --name and --shout"
git log --oneline --all
