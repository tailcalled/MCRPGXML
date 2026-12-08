# 11a. A boss bar with the CreateWorldFog flag (written into the world by make_pack.py):
# the client draws fog from 10 to 96 blocks, like at the Ender Dragon. No registry content.
bossbar set fog:wall players @a
bossbar set fog:wall visible true
tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"boss-bar fog on (10-96 blocks)","color":"white"}]
