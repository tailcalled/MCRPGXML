scoreboard players operation #clock_applied fog.gloom = #clock fog.gloom
execute store result storage fog:tmp t int 1 run scoreboard players get #clock fog.gloom
function fog:clock/set with storage fog:tmp
