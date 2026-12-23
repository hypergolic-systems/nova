# Landing legs

A landing leg folds out, stands on the ground and carries its vessel on a spring and a damper of its own. What it takes to move one, how it bears a load, how it lands and how it breaks. How rules are written and kept: [`README.md`](README.md). Its motor on the electrical bus is in [`power.md`](power.md) (POW-18, POW-24); that legs are not staged is STAGE-3 in [`staging.md`](staging.md); setting one to launch extended is EDIT-38 in [`editor.md`](editor.md).

A leg has a *housing*, fixed to the craft, and a *strut* that slides in it along one line, the leg's *axis*, with a *foot* at its end. Its *travel* is how far the strut can be pushed in from fully extended. Every figure of a leg (its travel, spring, damping, strength, stop, motor) is in its definition (`specs/part-data.md`); its shape, its axis and where its foot is are its model's.

## 1. Moving

**LEG-1.** A leg answers the player from the moment it flies: it waits for no stage. The player extends or retracts all of a vessel's legs at once, or named legs; what is asked for is a state (extended or retracted), never "the other one", so asking twice does no harm. A leg asked to turn back half way does so from where it is.

**LEG-2.** A leg with full power and no load takes its definition's time for the whole way, either way. It draws its motor's power while it has any way to go and nothing at rest. With less power it moves slower in proportion, and with none it stays where it is, and goes on by itself when power returns.

**LEG-3.** A leg first swings out, and then its strut slides out along its axis. While it swings, it bears nothing on its foot; from the moment the foot is on the axis it stands on whatever it meets. Retracting is the same the other way.

**LEG-4.** With its foot on the ground a leg's strut slides at no more than 0.2 m/s, out or in, so that a craft is lifted and let down and never thrown. Extending against a load, the motor slows further in proportion to the load along the leg, and at the *lift* its definition states it stalls and holds. So legs put out under a craft that stands on something else lift it, gently, if together they can; if they cannot, they push up to their lift and stay there until the load is less. A motor never lets go and is never driven back: with no power a leg holds as it is. Retracting, it lets the craft down at the pace it moves.

**LEG-5.** A vessel on rails on the ground keeps its legs where they are: they go on when it is off them. In space they move on rails as anywhere.

**LEG-6.** Legs move in flight as on the ground. A vessel in free flight whose leg moves keeps its momentum and angular momentum: the only change is that of the leg's own mass being elsewhere.

## 2. Standing

**LEG-7.** The strut stands on a spring held in by a *preload*: under a load below the preload the strut stays out, and beyond it the spring gives by its rate. So a craft within its legs' rating stands on them as on solid ground, and does not sway or lean on soft legs; the springs are there for landing. Damping resists the motion, less as the strut is pushed in than as it comes out, so a landing is taken softly and is not given back: a craft that lands within its legs' travel does not leave the ground again.

**LEG-8.** A foot only pushes. It never pulls on the ground, and it holds against sliding by friction as any part does. A foot lifted off the ground comes out to its full length again as fast as its damping lets it.

**LEG-9.** A foot turns freely at its ankle and lies flat on what it stands on: the leg takes no moment there.

**LEG-10.** All of a vessel's feet and whatever else of it is on the ground bear it together: each leg takes the share its own spring and place give it, and together they hold exactly the vessel's weight at rest. A leg takes no more or less because of the order it was built in.

**LEG-11.** Standing on its legs, a vessel comes to rest and stays there: it neither creeps nor sways, and gives back none of what the landing brought. On a slope it stands as long as its centre of mass is over the ground between its feet and friction holds them.

**LEG-12.** A leg's rated load is two thirds of its preload. A craft that weighs that much per leg stands with its struts out and lands at 4 m/s with travel to spare. One heavier than the preload stands with its struts partly in, sways, and has little left for landing; one much lighter lands stiffly.

**LEG-13.** On another vessel, a foot stands as a solid part would, at the length the leg has when it meets it.
Open: suspension between two vessels.

## 3. Breaking

**LEG-14.** At the end of its travel the strut meets its *stop*, which bears whatever the leg can: with it the leg bears up to its *strength*, and no more. A leg pressed harder gives way in its stop at that load; one pressed through its stop breaks and is destroyed. So a leg that breaks has taken out of the landing what it could, and has never passed on to the part it is on more than its strength along its axis.

**LEG-15.** A foot coming down along its leg does not strike: the suspension takes it. Only the part of its speed across the axis counts against the leg's crash tolerance (VES-1): a leg dragged sideways into a wall is wrecked by it, one set down hard is not until it is through its stop. A leg wrecked by a strike takes from the craft's motion what any destroyed part does (VES-3); what a leg's suspension takes, until it breaks (LEG-14), is besides that, and a leg goes on bearing its load whatever else of the craft crumples in the same moment.

**LEG-16.** The leg's joint to its craft can fail under its load as any joint can (VES-1, VES-2).

## 4. What there is to know

**LEG-17.** For each leg the player knows whether it is folded, moving, stalled or out, how far; what it bears against its strength; and how much of its travel is used.

**LEG-18.** A saved game holds each leg as it is, on its way or standing, and what it was asked to do: loaded, it goes on from there.
