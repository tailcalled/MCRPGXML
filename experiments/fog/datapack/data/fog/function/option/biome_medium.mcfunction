# 5. Biome fog: the Mirefen and the road into it become a fog biome, medium fog (8-48).
function fog:zones/fill {level:"medium"}
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"biome fog: medium fog (8-48), over the road and the Mirefen","color":"white"}]
