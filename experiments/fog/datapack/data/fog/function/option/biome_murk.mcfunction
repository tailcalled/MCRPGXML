# 5. Biome fog: the Mirefen and the road into it become a fog biome, green murk (4-32).
function fog:zones/fill {level:"murk"}
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"biome fog: green murk (4-32), over the road and the Mirefen","color":"white"}]
