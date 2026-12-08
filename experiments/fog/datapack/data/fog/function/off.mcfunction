# Everything off.
function fog:stop/blindness
function fog:stop/darkness
function fog:stop/freezing
function fog:stop/particles
function fog:stop/biome
function fog:stop/clock
function fog:stop/bossbar
function fog:stop/veil
function fog:stop/sheets
function fog:stop/mood
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"all fog off","color":"white"}]
