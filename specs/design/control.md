# Control

How a vessel is turned and translated: which vessels are controlled, the player's input, SAS, the RCS switch, the part a vessel is controlled from, and how the work of turning and translating is shared among engine gimbals, reaction wheels and RCS thrusters. How rules are written and kept: [`README.md`](README.md). What a gimbal is and what RCS burns are in [`engines.md`](engines.md) (ENG-17, ENG-19); what a reaction wheel draws is [`power.md`](power.md) POW-22; what the player's input spends, and what a vessel without authority to command loses, is [`command.md`](command.md) (CMD-4, CMD-5).

Units: torque in newton-metres, force in newtons, angles in degrees.

This spec names no part. Each actuator's figures (a gimbal's range, a wheel's torque, a thruster's thrust per nozzle) are in its part's definition (`specs/part-data.md`). Examples use hypothetical parts.

## 1. Which vessels are controlled

**CTL-1.** A vessel is *in control* while it can be controlled (CMD-10) from a part whose avionics are fully powered (POW-20): a pod or cockpit with a kerbal who can fly at its Flight Controls, or a probe core. Being in control is not the same as having authority to command (CMD-5): a vessel in control whose store is empty still holds its attitude with SAS, and only the player's input is dropped. A vessel out of control has no attitude control at all: SAS does not hold, the player's input is ignored, its gimbals are centred, its wheels are idle and its RCS thrusters do not fire. A dropped stage with no command part tumbles as physics leaves it.

**CTL-2.** The vessel the player flies, while in control, takes the player's input (CTL-6) and holds its attitude while SAS is on (CTL-9). Whether SAS is on or off, its gimbals and wheels cancel its engines' own torque (CTL-15).

**CTL-3.** Any other vessel near enough to the flown one to be under physics is controlled while it is in control and its SAS is on: it holds its attitude and cancels its engines' own torque as the flown vessel does, with no input from the player. With SAS off it does nothing: gimbals centred, wheels idle, RCS silent.

**CTL-4.** A vessel on rails (in time warp, or too far from the flown vessel to be under physics) has no actuator working: nothing turns it, nothing fires, and nothing is spent for attitude control. It keeps the attitude it had.

## 2. Attitude authority and the player's input

**CTL-5.** A vessel's *attitude authority* is the most torque it can give now about each of its control axes (pitch, yaw and roll), each way, and the most force it can give now along each of its translation axes (right, up and forward), each way, by the rules of §4: from its gimbals at the thrust their engines give now, its wheels at what their stores and the bus allow, and its RCS thrusters while RCS is on and their propellant reaches them. It is counted after the cancelling of the engines' own torque (CTL-15): a gimbal or wheel busy cancelling has only the rest of its range to give. A vessel with no actuator able to act has no attitude authority on any axis. (This is not CMD-5's authority to command, which decides whether the player's input counts at all.)

**CTL-6.** The player's input is pitch, yaw and roll, and translation along the three axes, each from -1 to 1, in the axes of the part the vessel is controlled from (CTL-12). Each axis is a fraction of the vessel's attitude authority on that axis, that way, now: full pitch up asks for the most pitch-up torque the vessel can give, full translation forward the most forward force. Half input asks for half of it.

## 3. SAS, RCS and the control point

**CTL-7.** SAS is switched on and off by the player, vessel by vessel, and is saved with the vessel. A vessel left with SAS on keeps holding its attitude while the player flies another, for as long as it stays in control and under physics (CTL-3). A vessel that separates from another keeps its SAS and RCS switches.

**CTL-8.** SAS has a mode. In *hold* it holds an attitude (CTL-9). In the others it points the vessel's forward axis along a direction worked out from the vessel's own trajectory and target, kept up to date as they change: prograde, retrograde, normal, anti-normal, radial out, radial in, toward the target, away from the target, and along the next manoeuvre. The directions are those of the vessel's reference frame (CTL-25): prograde is along its motion over the ground in *surface* and along its orbit in *orbit*. While the motion a mode follows is too slow to give a direction, SAS holds instead. Every vessel SAS can hold has every mode.

**CTL-25.** A vessel has a *reference frame*, one for SAS and for the navball, so that what the player reads and what SAS does are always measured against the same thing: *surface*, which turns with the body below; *orbit*, which does not turn; or *target*, which is relative to the vessel's target and does not turn. Close to the ground it is surface and otherwise orbit: a vessel climbing past 6 % of the body's radius goes to orbit, and one descending past 5.5 % goes to surface (36 km and 33 km at Kerbin). A vessel that comes into being between the two starts in surface. The player can choose another, and the choice stands until the vessel next passes from one side to the other. It is saved with the vessel.

**CTL-9.** In hold, SAS holds the attitude the vessel had when SAS was switched on, fixed in its reference frame (CTL-25): in surface it turns with the body, so a vessel hovering stays upright. When the frame changes, SAS goes on from the attitude it was holding, with no jump. While the player turns the vessel on any axis, SAS lets go of that axis and steadies the others; when the player lets go of every axis, SAS holds the attitude the vessel has then.

A vessel that stands on the ground by itself asks nothing of its wheels, whatever its frame: once it has settled, the attitude it holds is the one it rests in, turning with the ground. A vessel that stands only because SAS holds it (top-heavy on a slope, or up on one edge) is held for as long as SAS can hold it. SAS tells the two apart by letting its torque go once the vessel is still with no engine pushing: one that stays is at rest, and one that starts to move is caught at once, on the attitude it was holding, and tried again ever more rarely. It never lets go of a vessel it might not catch: one it needs most of its attitude authority to hold is simply held. While a vessel rocks on its base, SAS gives it all its help. One that leaves the ground from rest, or lights an engine, is held at the attitude it rested in, with no jump.

**CTL-10.** SAS asks for torque as the player does (§4), in addition to the player's input. From a disturbance the vessel has the attitude authority to take out, it settles back on its attitude without lasting oscillation. It acts on the vessel's rotation as a whole, as it is in the step it acts in. It suits a light probe and a heavy lander alike: how hard it acts follows the vessel's mass, its distribution and its attitude authority now. A torque it can foresee (the air's, from the vessel's shape and its flight) it takes out as part of what it asks for, within the vessel's attitude authority; a torque it does not foresee (a collision, the ground while the vessel is moving on it) it takes out as any other disturbance. Against the ground under a vessel that stands by itself it asks for nothing (CTL-9). With SAS off nothing counters the air's torque: the player flies against it.

**CTL-11.** RCS is switched on and off by the player, vessel by vessel, and is saved with the vessel. While it is off no RCS thruster fires, and RCS counts for nothing in the vessel's attitude authority (CTL-5).

**CTL-12.** A vessel is controlled from one of its parts, its *control point*. The control point's axes are the axes of the player's input (CTL-6) and of the vessel's attitude as the player sees it. By default it is the first part, in the order of the craft's parts, that the vessel can be controlled from (CMD-10): a pod or cockpit with a kerbal who can fly at its Flight Controls, or a probe core. When that part leaves the vessel, or can no longer control it, the vessel takes the default again; with no such part it has no control point and is not controlled (CTL-1). It is saved with the vessel.

**CTL-13.** The player can choose the part a vessel is controlled from: any command part or docking port on it. A part with a control direction of its own (a cockpit, a radial probe core, a docking port) is controlled from along it.

## 4. Sharing the work

**CTL-14.** Whatever asks for a turn or a translation (the player's input, SAS) asks the vessel as a whole, and attitude control decides how hard each actuator works to deliver it: every engine's gimbal, every reaction wheel, every RCS thruster. No actuator answers the player's input or SAS by itself.

**CTL-15.** What attitude control steers is the vessel's whole torque, its engines' own included. An engine's thrust whose line misses the vessel's centre of mass (a lopsided stage, a centre of mass that moves as tanks drain) makes a torque nobody asked for. Attitude control cancels it with gimbals and then wheels, and never with RCS: with no input and SAS off, a gimballed engine stands off centre to cancel its own lean and the vessel burns straight. What gimbals and wheels cannot cancel is left, and RCS never fires to cancel it. Only SAS, if on, may use RCS against it: the leftover turns the vessel like any other disturbance, and what SAS asks to take that out is a demand like the player's (CTL-16), served by every actuator including RCS. The cancelling comes first: the attitude authority of CTL-5 is counted from what the actuators have left once it is done.

**CTL-16.** Within the vessel's attitude authority (counted after the cancelling of CTL-15), the torque and force it is asked for are what it gives: its whole torque equals the torque asked for, plus whatever of its engines' own torque gimbals and wheels could not cancel (CTL-15), and its RCS force equals the force asked for, with no stray torque or force. A pure translation turns the vessel by nothing, as far as its thrusters allow.

**CTL-17.** When what is asked for is beyond the vessel's attitude authority it is scaled down along its own direction, so a saturated turn does not swing the vessel off the axis asked for: the torque given is parallel to the torque asked for, and the force given parallel to the force asked for. Rotation comes first: the most of the torque asked for that can be given, then, with that given, the most of the force asked for.

**CTL-18.** After the engines' own torque is cancelled (CTL-15), among the ways of giving what is asked for, the cheapest: gimbals first, which cost nothing; then wheels, which cost power; then RCS, which costs propellant. Wheels work only for what gimbals cannot give, and RCS fires only for what gimbals and wheels cannot give.

**CTL-19.** Gimbals give torque only. The sideways push of a swivelled nozzle is not counted as force given or as stray force; only RCS translates the vessel.

**CTL-20.** What each actuator can do:

| Actuator | It sets | Limits |
|---|---|---|
| Gimbal | the engine's deflection on its two axes | its full range (ENG-6), never scaled; its torque is its engine's thrust now times its lever, so none while the engine gives no thrust (ENG-17) |
| Reaction wheel | a torque about each of the vessel's control axes, however the part is mounted | its rated torque on each axis; less when its store is empty and the bus cannot keep up (POW-22) |
| RCS thruster | each nozzle's thrust, from none to full | none while RCS is off, or while no propellant reaches it (ENG-19) |

No actuator is set outside its limits, and none that is off, starved, switched off or out of power gives anything.

**CTL-21.** Lever arms and thrust lines are where the parts are on the vessel, which is rigid: an engine steers by where its nozzle points on it. The centre of mass is the parts' masses now at where they are.

**CTL-22.** What attitude control spends is what the vessel actually received, over the time it received it: RCS propellant for the impulse its thrusters gave (ENG-19), a wheel's energy for the torque it gave (POW-22). Nothing is spent for what was asked and not given.

**CTL-23.** Attitude control also steers with engines' throttles, by each engine's role, which is configuration of the craft, set by the player and saved with it: a *main* engine follows the vessel's throttle; a *balanced* engine follows it, trimmed down as far as needed for the vessel's engines together to push through its centre of mass; a *manoeuvre* engine fires only for attitude and translation, as an RCS thruster does; a *manual* engine follows the throttle and is never trimmed. A throttle is one more actuator, shared out with the others by its role's limits and cost.

## 5. What there is to know

**CTL-24.** For each vessel: whether it is in control (CTL-1), whether SAS is on and its mode, its reference frame (CTL-25), whether RCS is on, the part it is controlled from, and its attitude authority: the most torque about each control axis and the most force along each, each way (CTL-5).
