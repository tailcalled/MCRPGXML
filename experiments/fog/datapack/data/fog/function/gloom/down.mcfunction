execute if score #gloom fog.gloom matches 1.. run scoreboard players remove #gloom fog.gloom 1
tellraw @a [{"text":"[fog] gloom ","color":"gray"},{"score":{"name":"#gloom","objective":"fog.gloom"},"color":"white"}]
