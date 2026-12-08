# #gloom changed: repaint the zones with that stage, as a wipe of 2 chunks a tick (fog:zones/wipe_tick),
# west to east. A whole-zone fillbiome at once would stall the server for ~0.9 s.
scoreboard players operation #gloom_applied fog.gloom = #gloom fog.gloom
execute if score #gloom fog.gloom matches ..0 run data modify storage fog:wipe swamp set value "minecraft:swamp"
execute if score #gloom fog.gloom matches ..0 run data modify storage fog:wipe plains set value "minecraft:plains"
execute if score #gloom fog.gloom matches 1 run data modify storage fog:wipe swamp set value "fog:swamp_g1"
execute if score #gloom fog.gloom matches 1 run data modify storage fog:wipe plains set value "fog:plains_g1"
execute if score #gloom fog.gloom matches 2 run data modify storage fog:wipe swamp set value "fog:swamp_g2"
execute if score #gloom fog.gloom matches 2 run data modify storage fog:wipe plains set value "fog:plains_g2"
execute if score #gloom fog.gloom matches 3 run data modify storage fog:wipe swamp set value "fog:swamp_g3"
execute if score #gloom fog.gloom matches 3 run data modify storage fog:wipe plains set value "fog:plains_g3"
execute if score #gloom fog.gloom matches 4 run data modify storage fog:wipe swamp set value "fog:swamp_g4"
execute if score #gloom fog.gloom matches 4 run data modify storage fog:wipe plains set value "fog:plains_g4"
execute if score #gloom fog.gloom matches 5.. run data modify storage fog:wipe swamp set value "fog:swamp_g5"
execute if score #gloom fog.gloom matches 5.. run data modify storage fog:wipe plains set value "fog:plains_g5"
scoreboard players set #wipe_i fog.opt 0
scoreboard players set #wipe fog.opt 1
