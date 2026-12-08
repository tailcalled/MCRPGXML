# Move #clock 10 towards #clock_target.
execute if score #clock fog.gloom < #clock_target fog.gloom run scoreboard players add #clock fog.gloom 10
execute if score #clock fog.gloom > #clock_target fog.gloom run scoreboard players remove #clock fog.gloom 10
scoreboard players operation #d fog.gloom = #clock_target fog.gloom
scoreboard players operation #d fog.gloom -= #clock fog.gloom
execute if score #d fog.gloom matches -9..9 run scoreboard players operation #clock fog.gloom = #clock_target fog.gloom
execute if score #clock fog.gloom = #clock_target fog.gloom if score #clock_back fog.opt matches 1 run function fog:clock/back
