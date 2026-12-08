# Every tick, round each player (sent to players within 32 blocks, as `normal` particles are).
# Spread (dx dy dz) is about 10 blocks round the player; count is per tick.
execute if score #particles fog.opt matches 1 as @a at @s run particle minecraft:white_ash ~ ~2 ~ 10 4 10 0 60
execute if score #particles fog.opt matches 2 as @a at @s run particle minecraft:campfire_cosy_smoke ~ ~-0.5 ~ 10 0.3 10 0.002 2
execute if score #particles fog.opt matches 3 as @a at @s run particle minecraft:cloud ~ ~1 ~ 9 1.5 9 0.003 4
execute if score #particles fog.opt matches 4 as @a at @s run particle minecraft:spore_blossom_air ~ ~2 ~ 10 4 10 0 60
execute if score #particles fog.opt matches 5 as @a at @s run particle minecraft:dust{color:[0.86f,0.88f,0.9f],scale:4f} ~ ~1.5 ~ 10 3 10 0 25
execute if score #particles fog.opt matches 6 as @a at @s run particle minecraft:white_ash ~ ~2 ~ 10 4 10 0 40
execute if score #particles fog.opt matches 6 as @a at @s run particle minecraft:cloud ~ ~1 ~ 9 1.5 9 0.003 2
