# Runs at every (re)load. Scores:
#   fog.opt   which runtime options are on (#particles, #follow, #ramp, ...)
#   fog.gloom #gloom: the stepped biome fog, 0..5 (0 = no fog). Set it and the zones follow.
#             #clock_target: the gloom clock, 0..1000; #clock follows it by 10 a tick.
scoreboard objectives add fog.opt dummy
scoreboard objectives add fog.gloom dummy
execute unless score #gloom fog.gloom matches -2147483648.. run scoreboard players set #gloom fog.gloom 0
execute unless score #gloom_applied fog.gloom matches -2147483648.. run scoreboard players set #gloom_applied fog.gloom 0
execute unless score #clock fog.gloom matches -2147483648.. run scoreboard players set #clock fog.gloom 0
execute unless score #clock_target fog.gloom matches -2147483648.. run scoreboard players set #clock_target fog.gloom 0
execute unless score #clock_applied fog.gloom matches -2147483648.. run scoreboard players set #clock_applied fog.gloom -1
# The time of day when the pack was first loaded, for fog:stop/mood.
execute unless score #time0 fog.opt matches 0.. store result score #time0 fog.opt run time query time
# A fillbiome over the whole Mirefen changes ~3 million block positions; the default limit is 32768.
gamerule max_block_modifications 4000000
# The biome zones must be loaded for fillbiome to work.
function fog:zones/forceload
# The gloom clock stands still; only fog:clock/* moves it.
time of fog:gloom pause
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"Fog experiments loaded. ","color":"white"},{"text":"/function fog:help","color":"aqua","click_event":{"action":"suggest_command","command":"/function fog:help"}}]
