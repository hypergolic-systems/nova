# Aerodynamics

The forces air puts on a vessel: drag, lift and the moments they make, from the vessel's whole shape, its attitude to the airflow and the air it flies through; how stable a craft is; what the air can break. How rules are written and kept: [`README.md`](README.md). How a break-up is handled is in [`vessels.md`](vessels.md); heat is in [`thermal.md`](thermal.md).

Units: forces are newtons (N), areas square metres (m²), lengths metres (m), angles degrees, dynamic pressure pascals (Pa). Coefficients are dimensionless and are referred to the area they are stated against.

This spec names no part. Each part's aerodynamic figures (a wing's planform, a canopy's area, a part's strength) are in its part definition (`specs/part-data.md`); its shape is its model's, as KSP loaded it. Examples use hypothetical parts.

## 1. How the air treats a craft

**AERO-1.** The air treats a craft as if it were well faired. Craft are assembled from parts made to look right, with no way to smooth a joint, so joints and steps between parts of similar size, wing roots and small protrusions cost little. What the player can fix with the parts at hand costs much: a blunt nose, a payload wider than its stack with no fairing around it, a bare base behind a blunt end. The aerodynamics aims to feel realistic, not to be exact: where the two differ, the rules below are read for the feel.

A stack whose middle tank is a little narrower than its neighbours has nearly the drag of a stack of equal tanks. The same stack with a flat top instead of a nose cone has at least twice the drag, below Mach 1 and at it.

## 2. Where air acts

**AERO-2.** A vessel flying through an atmosphere under physics feels aerodynamic forces and moments: drag along the airflow, lift across it, and the moments about its centre of mass that the two make where they act. They follow from the vessel's shape, its attitude and motion relative to the air, and the air itself: its density, its speed of sound (so the Mach number) and its viscosity (so the Reynolds number). Wind is not modelled: the air turns with its body.

**AERO-3.** A vessel meets the air as one shape, not as a sum of parts. What decides its aerodynamics is its outer surface and how its cross-section changes along it. A part inside another (in a fairing or a closed cargo bay) or wholly behind another meets no airflow and adds nothing; two parts that touch present no faces to each other; a part changes the vessel's aerodynamics only as far as it changes that outer shape.

A stack of three tanks of the same width has the drag of one long cylinder, not of three short ones.

**AERO-4.** The shape follows the vessel. It changes when the structure changes (a stage dropped, a part broken off, a docking) and when a part changes its own shape: a fairing shed, a cargo bay opened, a panel or antenna unfolded, a parachute deployed, a control surface deflected. Between those changes it is fixed.

**AERO-5.** Aerodynamics acts only on vessels under physics. A vessel on rails in an atmosphere follows its trajectory without drag or lift (`architecture.md` §13 item 4).
Open: does a vessel on rails in an atmosphere feel drag?

## 3. Drag

**AERO-6.** Skin friction acts on every surface the air flows over, in proportion to that surface's area and the dynamic pressure. Its coefficient falls as the Reynolds number rises, and is that of turbulent flow above the transition Reynolds number and laminar flow below it.

**AERO-7.** Pressure drag follows the shape's cross-section along the airflow. A shape whose cross-section grows and shrinks smoothly has little; a blunt face, a large step in width (a payload much wider than its stack), and the base behind a blunt end have much; a small step between parts of similar width has little (AERO-1). A base with an engine firing from it has less base drag than a bare one.

**AERO-8.** Drag rises steeply from below Mach 1 (the drag rise), peaks near Mach 1 and falls slowly beyond. The rise begins at a lower Mach number, and the peak is higher, the more abruptly the shape's cross-sectional area changes along its length, judged over lengths comparable to the craft's rather than across a single joint (AERO-1): two craft with the same frontal area and the same cross-sectional area distribution have the same wave drag, whatever their shape in detail (the area rule).

A craft whose wings are added where its body narrows (its area kept smooth along its length) has less wave drag at Mach 1 than the same craft with the wings added to a straight body.

## 4. Lift

**AERO-9.** A body at an angle of attack makes lift and a moment as well as drag, more for a long slender body than a short wide one. A body with a cross-section that is not round makes lift that depends on the direction it is inclined in.

**AERO-10.** A wing makes lift in proportion to its area, the dynamic pressure and its lift slope, up to its stall. Its lift slope is that of its planform: higher for a wing of greater aspect ratio, lower for a swept wing, and changed by the Mach number (rising toward Mach 1, falling beyond it). A wing's planform (span, root and tip chord, sweep, the incidence it is mounted at) is its definition's; where it is mounted and at what angle are the craft's.

A wing of 10 m² at 4° making 20 kN of lift at a dynamic pressure of 10 kPa makes 10 kN at the same angle at 5 kPa.

**AERO-11.** A wing stalls past its critical angle of attack: its lift falls away and its drag rises. The critical angle is lower for a wing of greater aspect ratio. A stalled wing recovers only once its angle of attack is brought back below the critical angle by a margin.

**AERO-12.** A wing that makes lift makes induced drag, in proportion to the square of its lift and inversely to its aspect ratio. A wing in another's downwash or wake meets air turned or slowed by it and makes less lift than it would alone.

**AERO-13.** A control surface is a part of a wing that deflects, changing the wing's lift and the moment it makes. The control surfaces' deflections are decided with the vessel's other attitude effectors from the attitude demand, each within its own range. Flaps and spoilers are control surfaces that the player sets: a flap to one of its positions, raising lift and drag; a spoiler deployed or not, spoiling lift and raising drag.

## 5. Stability

**AERO-14.** A craft is statically stable in pitch and yaw where a small turn away from the airflow makes a moment turning it back: where its centre of pressure is behind its centre of mass. How far behind, over the craft's length, is its static margin. The margin changes with the Mach number and the angle of attack, and with the centre of mass as propellant is spent and stages are dropped.

**AERO-15.** A craft's aerodynamics, worked out for the craft in the editor, is the same as the same craft's in flight at the same condition (Mach number, angle of attack and sideslip, the air's density and temperature, the centre of mass). Nothing about it is worked out one way for the editor and another for flight.

## 6. Parachutes

**AERO-16.** A parachute's drag is its canopy's: the dynamic pressure times its canopy's area and drag coefficient, both its definition's, by how far it is deployed. Semi-deployed, it has its definition's share of its full drag. A parachute is armed when its stage fires; armed, it opens to its semi-deployed share when the air is dense enough (its definition's least pressure), and fully below its definition's height above the ground or the sea beneath the vessel. Each opening takes its definition's deploy time, and its drag grows steadily through it.

A parachute armed below the height it opens fully at opens from nothing to its full drag in one deploy time. One set to open fully at 1000 m does so 4000 m above sea level over a plateau 3000 m high.

## 7. What the air can break

**AERO-17.** Every part has a strength against aerodynamic load: its definition's greatest aerodynamic force on it, or for a wing its greatest load per area of wing. A part whose load passes its strength breaks off (VES-1 for what follows), as does a parachute deployed too fast for its canopy. The strength is the unit's own and does not change from one flight of it to the next.
Open: is a part's aerodynamic strength written into each unit when it is built, as failures are (`game-design.md` §5.2)?

## 8. Heat

**AERO-18.** Air flowing fast over a part heats it: its skin temperature and what an ablator loses follow from the flow this spec describes, with the same shape, shielding and Mach number as its forces (`part-data.md` §11, question 16).

## 9. What there is to know

**AERO-19.** For a craft in the editor, at a chosen Mach number, altitude and angle of attack: the lift, drag and their ratio; the drag coefficient against Mach number with the drag rise; the cross-sectional area along the craft's length; the centre of pressure against the centre of mass and the static margin, from the first stage to the last as the centre of mass moves; the stall angle; and the derivatives of the forces and moments with angle of attack, sideslip, pitch, yaw and roll rate and control deflection that say whether the craft is stable and how it answers its controls.

**AERO-20.** For a vessel in flight: the dynamic pressure, Mach number, angle of attack and sideslip, the lift, drag and their ratio, the static margin, and each part's aerodynamic load against its strength where it is near it.
