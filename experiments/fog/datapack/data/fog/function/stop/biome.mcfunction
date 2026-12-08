scoreboard players set #wipe fog.opt 0
function fog:zones/restore
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
scoreboard players set #ramp fog.opt 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"biomes restored","color":"white"}]
