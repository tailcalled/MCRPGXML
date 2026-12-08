# 10c. Walls of white stained glass (block displays, 0.1 thick) across the road, every 8 blocks.
function fog:stop/sheets_quiet
summon minecraft:block_display 206 62 49 {Tags:["fog.sheet"],block_state:{Name:"minecraft:white_stained_glass"},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[0.1f,12f,40f]}}
summon minecraft:block_display 214 62 49 {Tags:["fog.sheet"],block_state:{Name:"minecraft:white_stained_glass"},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[0.1f,12f,40f]}}
summon minecraft:block_display 222 62 49 {Tags:["fog.sheet"],block_state:{Name:"minecraft:white_stained_glass"},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[0.1f,12f,40f]}}
summon minecraft:block_display 230 62 49 {Tags:["fog.sheet"],block_state:{Name:"minecraft:white_stained_glass"},transformation:{left_rotation:[0f,0f,0f,1f],right_rotation:[0f,0f,0f,1f],translation:[0f,0f,0f],scale:[0.1f,12f,40f]}}
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"glass fog walls across the road at x 206..230 (go: fog:go/road)","color":"white"}]
