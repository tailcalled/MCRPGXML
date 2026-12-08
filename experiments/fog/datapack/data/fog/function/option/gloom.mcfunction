# 5c. Stepped biome fog driven by a score: #gloom fog.gloom 0..5 (fog:gloom/up, fog:gloom/down).
scoreboard players set #gloom fog.gloom 3
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"gloom 3 of 5; /function fog:gloom/up or fog:gloom/down","color":"white"}]
