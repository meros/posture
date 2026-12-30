#!/usr/bin/env bash
# get.sh FOLDER: the paintings, the books and the music of the pictures, once.
# docs/screenshots/SOURCES.md says where each is from. PATH has the programs of apps.nix.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)" to="$1"
[ ! -e "$to/done" ] || exit 0
mkdir -p "$to"/{raw,wall,books,music}
fetch() { [ -s "$to/raw/$1" ] || curl -fsSL --retry 2 -A 'picture-script/1.0' -o "$to/raw/$1" "$2"; }

# painting NAME FILE CROP...: cut to the shape of the screen, and a square of it for the player
painting() {
  local name="$1" file="$2"; shift 2
  fetch "$name.jpg" "https://images.metmuseum.org/CRDImages/ad/original/$file"
  magick "$to/raw/$name.jpg" "$@" +repage -resize '2880x1800^' -gravity center -extent 2880x1800 -quality 93 "$to/wall/$name.jpg"
  magick "$to/wall/$name.jpg" -gravity west -crop 1500x1500+150+150 +repage -resize 600x -quality 90 "$to/raw/$name-cover.jpg"
}
painting mountain DT9506.jpg -shave 60x60
painting foggy APS530.jpg -shave 90x90 -rotate 0.35 -gravity center -crop 2560x1600+0-20
painting meadows DT2050.jpg -shave 60x60 -gravity east -crop 2634x1646+0+0

# book NAME NUMBER TITLE AUTHOR HEADING FIRST-WORDS
book() {
  fetch "$1.txt" "https://www.gutenberg.org/ebooks/$2.txt.utf-8"
  python3 -I "$here/book.py" "$to/raw/$1.txt" "$to/books/$1.epub" "${@:3}"
}
book summit 41234 'Scrambles Amongst the Alps' 'Edward Whymper' 'The Summit, 1865' 'The day was one of those superlatively'
book ponds 205 'Walden' 'Henry David Thoreau' 'The Ponds' 'A lake is the landscape'
book river 4232 'A Week on the Concord and Merrimack Rivers' 'Henry David Thoreau' 'Sunday' 'Unlike the Concord, the Merrimack'

fetch prelude.mp3 'https://archive.org/download/bach-well-tempered-clavier-book-1/Kimiko%20Ishizaka%20-%20Bach-%20Well-Tempered%20Clavier%2C%20Book%201%20-%2001%20Prelude%20No.%201%20in%20C%20major%2C%20BWV%20846.mp3'
for name in mountain foggy meadows; do
  ffmpeg -v error -y -i "$to/raw/prelude.mp3" -i "$to/raw/$name-cover.jpg" -map 0:a -map 1 -c copy -map_metadata -1 \
    -metadata title='Prelude No. 1 in C major' -metadata artist='Kimiko Ishizaka' \
    -metadata album="Open Well-Tempered Clavier" -disposition:v attached_pic "$to/music/$name.mp3"
done
touch "$to/done"
