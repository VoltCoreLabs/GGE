# Connected owned joint diffuse → G01 selected markers

Windows x64 development fixture
`actual_selected_g01_includes_joint_diffuse_work_only_in_whole_aggregate`
reuses the existing actual D32/MRT floor/wall/known aperture producer,
independent f64 gather/temporal/composition oracle and the original G01
histogram/EV/SDR/HUD encoder and color oracles. The two prior AO and diffuse
tests remain intact; G01 helper bodies are mechanically shared in a private
test module, not a new shader or a runtime API.

The checked dependency is the actual current joint G03/G04 HDR export into
G01's histogram, preview and HUD's explicit current-HDR witness. The meter
is its own exact paired history link, HUD is a distinct current display-
encoded source. Histogram/preview/HUD crossed to the original instead of
the actual composite are refused at recipe attachment with unchanged
native input state and fully initialized scratch sentinels. Both ordinary
all-single and joint-only profiling refuse this mixed graph. The selected
G01 plan admits exactly four G01 native stage marker keys (1,0–3).
Sealed active coverage: four measured stages, three joint diffuse stages
only inside the aggregate, one actual geometry pass, zero generic and zero
omitted single-effect stages: eight total actual passes. There is no
individual G03/G04 marker, inferred subtraction, double counting or total
computed by summing markers.

Five actual active frames cover cold, warm with raised known source,
bounce-only with motion rejection, sky-only without old disabled history,
and a second fresh cold with the original exact source/settings and changed
HUD. The original independent f64 diffuse oracle verifies all actual pixels
and both lanes; the actual current HDR histogram must be nonvacuously
different from raw source. The G01 oracle checks all 256 bins, exact
current/preceding EV, every pre-HUD SDR and final source-over pixel. The
first and second cold actual HDR bytes, histogram, meter and pre-HUD bytes
match exactly, while the actual final HUD result changes. Current source
arrays and HUDs are read back; the actual distinct offscreen consumer
CopyResource, Flush, native health check and raw readback occur only after
the aggregate/guard ends, not inside a measured interval.

One real slot records frame 1, frame 2 is deliberately Full but really
renders and verifies output, subsequent frames record separately. Native
marker owner/frame, sealed successful-plan coverage, actual common clock,
exact four keys, ordered containment and checked integer calibration are
validated before direct stdout. Invalid raw frames are wholly discarded.
Foreign/zero submission and both crossed real prior meter/diffuse backing
refuse before any timing/dispatch. OFF returns original actual identity,
no optional query or dispatch; readback and separate HDR consumer match
source. Warm after OFF refuses unavailable history. A real high SRV alias
at the final HUD target refuses that final native pass after real joint
and G01 prefix work: no successful output/consumer receipt, whole aggregate
and every marker discarded, unchanged actual final/consumer bytes, restored
guard and poisoned retry refusal.

This is authored native WARP coverage, not an actual run until Windows
CI executes it. Raw intervals are software-adapter graph-only measurements,
not an actual hardware frame, physical GPU cost, FPS, gameplay, production
effect admission or a real consumer Present/owner runtime ACK.
