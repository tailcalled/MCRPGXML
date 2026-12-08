$execute as @a unless items entity @s weapon.offhand *[!custom_data~{fog:1b}] run item replace entity @s weapon.offhand with minecraft:paper[equippable={slot:"offhand",camera_overlay:"fog:misc/veil_$(n)"},item_model="fog:nothing",item_name="Fog veil",custom_data={fog:1b}]
execute as @a if items entity @s weapon.offhand *[!custom_data~{fog:1b}] run tellraw @s {"text":"[fog] your off hand is full: empty it first","color":"red"}
$tellraw @a [{"text":"[fog] ","color":"gray"},{"text":"veil $(n) in the off hand","color":"white"}]
