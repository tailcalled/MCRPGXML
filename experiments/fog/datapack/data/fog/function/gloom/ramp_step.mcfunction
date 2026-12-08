scoreboard players set #ramp_t fog.opt 0
execute if score #ramp_dir fog.opt matches 1 run scoreboard players add #gloom fog.gloom 1
execute if score #ramp_dir fog.opt matches -1 run scoreboard players remove #gloom fog.gloom 1
execute if score #gloom fog.gloom matches 5.. run scoreboard players set #ramp_dir fog.opt -1
execute if score #gloom fog.gloom matches ..0 run scoreboard players set #ramp fog.opt 0
tellraw @a [{"text":"[fog] gloom ","color":"gray"},{"score":{"name":"#gloom","objective":"fog.gloom"},"color":"white"}]
