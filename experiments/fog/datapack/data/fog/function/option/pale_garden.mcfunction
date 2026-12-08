# 5b. No registry content: the vanilla pale garden biome (fog COLOUR and sky only, pale grass,
# no music). Its fog distance is the normal one.
function fog:zones/pale
scoreboard players set #gloom fog.gloom 0
scoreboard players set #gloom_applied fog.gloom 0
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"pale garden biome over the road and the Mirefen","color":"white"}]
