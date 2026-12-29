# Asks the completion function of a program for its words. Run by programs.rs:
#   $1 bash-completion's main file   $2 which word the cursor is in
#   $3 the line                      $4… its words, split as bash splits them
# Writes what the function set with compopt, then each word, all with a NUL
# after it, and an empty one last. The words are arguments: none is evaluated.
exec 3>&1 >/dev/null 2>&1
library=$1 at=$2 line=$3
shift 3
shopt -s extglob progcomp
. "$library" || exit

# Outside a real Tab the builtin refuses.
declare -A pstr_options=()
compopt() {
  local word sign=
  for word; do
    case $word in
      [-+]o) sign=${word%o} ;;
      -*) ;;
      *) if [[ $sign == - ]]; then pstr_options[$word]=1; else unset "pstr_options[$word]"; fi ;;
    esac
  done
  return 0
}

if declare -F _comp_load >/dev/null; then
  _comp_load -- "$1"
else
  __load_completion "$1"
fi
spec=$(complete -p -- "$1") || exit
[[ $spec =~ \ -F\ ([^\ ]+) ]] || exit
pstr_function=${BASH_REMATCH[1]}
for word in nospace filenames; do
  [[ $spec == *"-o $word "* ]] && pstr_options[$word]=1
done

COMP_WORDBREAKS=$' \t\n"\'><=;|&(:'
COMP_WORDS=("$@") COMP_CWORD=$at COMP_LINE=$line COMP_POINT=${#line}
COMP_TYPE=9 COMP_KEY=9 COMPREPLY=()
"$pstr_function" "$1" "${COMP_WORDS[at]}" "${COMP_WORDS[at - 1]}"

printf 'options %s\0' "${!pstr_options[*]}" >&3
for word in "${COMPREPLY[@]}"; do
  [[ $word ]] && printf '%s\0' "$word" >&3
done
printf '\0' >&3
