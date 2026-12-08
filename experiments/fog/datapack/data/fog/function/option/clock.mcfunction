# 5e. Map-wide fog from a timeline on our own world clock: gloom 500 of 1000 (fog ends at 56).
scoreboard players set #clock_target fog.gloom 500
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"gloom clock -> 500 (map-wide, eases there in ~2.5 s)","color":"white"}]
