execute if score #particles fog.opt matches 1.. run function fog:particles/tick
execute if score #follow fog.opt matches 1 run function fog:sheets/follow
execute if score #ramp fog.opt matches 1 run function fog:gloom/ramp_tick
execute unless score #gloom fog.gloom = #gloom_applied fog.gloom run function fog:gloom/apply
execute if score #wipe fog.opt matches 1 run function fog:zones/wipe_tick
execute unless score #clock fog.gloom = #clock_target fog.gloom run function fog:clock/step
execute unless score #clock fog.gloom = #clock_applied fog.gloom run function fog:clock/apply
execute as @a[tag=!fog.booked] run function fog:book
