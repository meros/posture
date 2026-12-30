# on: sway
# Hay weather: the editor on one side, the meadow on the other, and the pointer on workspace 2.
stands title=apca.rs 726 0 690 834
MONO=9.5 LINE=14 desktop dark meadows everforest_dark '#a7c080' '#7a8478' '#191813'
m workspace number 3; player meadows
m workspace number 2; reader river; editor /show/notes/hay.md 1
m workspace number 1; editor /crates/tokens/src/apca.rs 40
mkfifo /tmp/pointer; python3 /pointer.py 1440 900 </tmp/pointer & exec 8>/tmp/pointer
sleep 1; echo 'move 88 872' >&8; sleep .5; echo 'move 86 874' >&8
shot sway-dark 3
exec 8>&-
