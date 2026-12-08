# 5f. The gloom clock eases 0 -> 1000 -> 0 smoothly (10 a tick, 5 s each way).
scoreboard players set #clock fog.gloom 0
scoreboard players set #clock_target fog.gloom 1000
scoreboard players set #clock_back fog.opt 1
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"gloom clock: 0 -> 1000 -> 0","color":"white"}]
