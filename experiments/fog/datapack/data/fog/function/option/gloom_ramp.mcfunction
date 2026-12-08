# 5d. Gloom rises 0 -> 5, one stage every 3 seconds, then falls back to 0.
scoreboard players set #gloom fog.gloom 0
scoreboard players set #ramp fog.opt 1
scoreboard players set #ramp_dir fog.opt 1
scoreboard players set #ramp_t fog.opt 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"gloom ramp: up to 5 and back","color":"white"}]
