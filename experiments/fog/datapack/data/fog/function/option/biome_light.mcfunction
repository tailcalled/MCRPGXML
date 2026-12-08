# 5. Biome fog: the Mirefen and the road into it become a fog biome, light fog (16-96 blocks).
function fog:zones/fill {level:"light"}
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"biome fog: light fog (16-96 blocks), over the road and the Mirefen","color":"white"}]
