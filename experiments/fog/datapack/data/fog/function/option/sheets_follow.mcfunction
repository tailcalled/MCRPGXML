# 10b. Three fog sheets that keep 7, 14 and 21 blocks ahead of the (first) player. Solo only.
function fog:stop/sheets_quiet
summon minecraft:text_display ~ ~ ~ {Tags:["fog.sheet","fog.f1"],text:" ",background:956301311,billboard:"center",teleport_duration:2,brightness:{sky:15,block:15},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[160f,40f,1f]}}
summon minecraft:text_display ~ ~ ~ {Tags:["fog.sheet","fog.f2"],text:" ",background:956301311,billboard:"center",teleport_duration:2,brightness:{sky:15,block:15},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[200f,50f,1f]}}
summon minecraft:text_display ~ ~ ~ {Tags:["fog.sheet","fog.f3"],text:" ",background:1442840575,billboard:"center",teleport_duration:2,brightness:{sky:15,block:15},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[260f,65f,1f]}}
scoreboard players set #follow fog.opt 1
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"three fog sheets ahead of you","color":"white"}]
