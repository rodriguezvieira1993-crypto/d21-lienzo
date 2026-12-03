#!/usr/bin/env bash
# D21 Lienzo: trae storytold/photocraft (rama main) y la fusiona sobre la rama actual.
# Lo usan la tarea de los domingos y quien sincronice a mano. Los workflows de upstream no viven
# en la rama d21 (correrían en la copia): los conflictos en .github/workflows se resuelven
# quitando el archivo de upstream, y los que lleguen nuevos también se quitan.
# Sale con 1 si hay conflictos en el código; deja la lista en conflictos.txt.
set -euo pipefail

git remote get-url upstream >/dev/null 2>&1 || git remote add upstream https://github.com/storytold/photocraft.git
git fetch --no-tags --quiet upstream main

if ! git merge --no-edit --no-ff --quiet upstream/main; then
  while IFS= read -r f; do
    case "$f" in .github/workflows/*) git rm -q -f -- "$f" ;; esac
  done < <(git diff --name-only --diff-filter=U)
  if [ -n "$(git diff --name-only --diff-filter=U)" ]; then
    git diff --name-only --diff-filter=U | tee conflictos.txt
    git merge --abort
    exit 1
  fi
  git commit --no-edit --quiet
fi

quitar=0
for f in .github/workflows/*; do
  [ -e "$f" ] || continue
  case "$(basename "$f")" in d21-*) ;; *) git rm -q -f -- "$f"; quitar=1 ;; esac
done
if [ "$quitar" = 1 ]; then git commit --quiet -m "d21: sin los workflows de upstream"; fi
echo "fusionado con upstream/main $(git rev-parse --short upstream/main)"
