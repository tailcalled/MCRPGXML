weather clear
execute store result storage fog:tmp time0 int 1 run scoreboard players get #time0 fog.opt
function fog:stop/mood_time with storage fog:tmp
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"weather clear, time back","color":"white"}]
