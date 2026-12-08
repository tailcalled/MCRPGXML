# 5e. The gloom clock at 1000: fog ends at 16 blocks, everywhere.
scoreboard players set #clock_target fog.gloom 1000
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"gloom clock -> 1000","color":"white"}]
