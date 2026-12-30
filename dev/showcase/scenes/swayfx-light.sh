# on: swayfx
# A pale morning by the water: notes, a book and some music. Then the launcher over all of it.
stands title=ponds.md 0 0 560 410
stands app_id=com.github.johnfactotum.Foliate 0 422 560 412
stands app_id=io.bassi.Amberol 1052 170 364 664
ALPHA=0.80 TINT_COLOUR=1 desktop light foggy solarized_light '#2a7f86' '#8a9698' '#fdf6e3'
m workspace number 2; open foot
m workspace number 1; player foggy; reader ponds; editor /show/notes/ponds.md 1
notify-send -t 60000 -a Calendar 'Boat to the island' 'From the north landing, at ten'
shot swayfx-light
/posture/posture launcher; sleep 2; key theme
shot swayfx-launcher 3
