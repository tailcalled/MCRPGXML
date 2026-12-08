# 5. Biome fog: the Mirefen and the road into it become a fog biome, heavy fog (2-24).
function fog:zones/fill {level:"heavy"}
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"biome fog: heavy fog (2-24), over the road and the Mirefen","color":"white"}]
