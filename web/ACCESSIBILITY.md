# Map and guide accessibility checks

Use only the bundled samples for screenshots. Record browser, device, OS,
zoom, screen reader, input mode, app revision and pass or fail per task.
Describe the first lost focus target or missing announcement on a failure.

## Automated runs

From `web` run `npm run test:smoke -- compact.spec.ts context.spec.ts selection.spec.ts`
for OPFS, keyboard, rotation, focus restoration, supported pointer gestures
and a query returning 110 Portland rows. Build the PDX pack to include that case.
Run `npm run test:guide` against the rendered site after `npm run build`.
The guide suite uses reduced motion, verifies an accessible diagram name,
keyboard node selection and a table limited to 100 of 125 results.

Linux Chromium, synthetic fixtures, warehouse and the example Portland graph
passed the 12 map checks at 360, 390, 768 and 1440 CSS pixels, including a
shorter viewport to simulate keyboard space. The rendered guide passed with
both screen positions and the route closure. These checks exercise browser
semantics. A separate `npm run test:zoom` run passed on Debian 13 with
Chromium 156.0.8078.79 using the current 86-page Quarto build. When
using Chromium set `CHROME_BIN` to the executable. The default is
installed Chrome. The test applies the browser zoom preference only to
a disposable profile, verifies a 1280 px viewport becomes 640 CSS pixels
at device pixel ratio 2 and visual viewport scale 1, and checks for
page overflow. It uses reduced motion and only local page requests.

Keyboard selection of Pioneer Tower, leaving the picker with Tab,
the 36 m and 0 m screen outcomes, five uncertain samples and the 600 m
detour with no return were verified. The fixture map opened at step
one. The test also reads the accessibility tree for the selected tower,
uncertainty and route. Screen reader speech, glare and hardware keyboard
behavior still need the manual session below.

## Manual procedure

1. Start with a 1280 px desktop browser at 200% zoom. Turn on reduced motion.
   Enable NVDA with Firefox or VoiceOver with Safari. Use Tab and Shift+Tab
   from the store selector through tools. Use arrow keys for adjacent tabs.
   Verify the focused control has a bright outline and can be reached without
   dragging. Escape should leave a sheet or return from the inspector.
2. Visit `javascript.html#zoning`. Without touching the canvas, choose
   **Inspect a node**, select Pioneer Tower and read its key and floor count.
   Compare the properties with the first row. Run an empty match and listen
   for a zero count. Verify that the previous inspector disappears.
3. On the homepage, switch between **Screen up** and **Screen removed**.
   Expect 36 m and 0 m respectively. The five unknown positions still show
   question marks. Distinguish blocked, visible and outside-view marks in
   monochrome. Repeat in daylight. With scripting disabled, read the static
   crossing and its caveat. With scripting enabled, close a–b in **Route
   rehearsal** and listen for the 600 m increase and failed return.
4. Open **Link to this step** in the map. Check that the URL includes only
   the sample, story and one-based step. Confirm that reduced motion prevents
   automatic flight, morph and time playback. Inspect the route outcome in
   text and the query table. Enable motion and verify Play still works.
5. On a phone, select a warehouse room by query, rotate and expand or hide
   the sheet. Open the software keyboard. Verify the caret, Run and status
   remain reachable and the selected room survives rotation. Repeat with
   touch exploration and the platform screen reader. Record any obscured
   control, clipped text, unexpected movement or duplicate speech.
