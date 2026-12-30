# on: swayfx
# A mountain lake at dusk: code on the left, a book on the right, and the peak between them.
stands title=motion.rs 0 0 640 834
stands app_id=com.github.johnfactotum.Foliate 1052 228 364 606
ALPHA=0.84 READER=16 MONO=9.5 LINE=14 desktop dark mountain tokyonight '#7aa2f7' '#5d6690' '#15181c'
m workspace number 3; player mountain
m workspace number 2; open foot
m workspace number 1; reader summit; editor /crates/tokens/src/motion.rs 41
notify-send -t 60000 -a Weather 'Clear until noon' 'Snow line at 2 600 m, light wind from the west'; sleep .4
notify-send -t 60000 -a Calendar 'Train to Zermatt' 'Platform 4, in 40 minutes'
shot swayfx-dark
