# 11b. The same with DarkenScreen too (the Wither's flag: a darker sky).
bossbar set fog:wall_dark players @a
bossbar set fog:wall_dark visible true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"boss-bar fog + darkened sky on","color":"white"}]
