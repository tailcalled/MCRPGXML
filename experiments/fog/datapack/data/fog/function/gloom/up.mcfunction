execute if score #gloom fog.gloom matches ..4 run scoreboard players add #gloom fog.gloom 1
tellraw @a [{"text":"[fog] gloom ","color":"gray"},{"score":{"name":"#gloom","objective":"fog.gloom"},"color":"white"}]
