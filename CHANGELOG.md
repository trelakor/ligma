# Changelog

Every release needs a section here, headed `## <version> - <date>`, before it's tagged. The release workflow puts that section in the GitHub release notes and fails without it.

## 0.50.6 - 2026-12-21

- Tools and modes, in Settings > Editor > Toolbar, shows Figma's toolbar as your files have it. Drag a tool to move it, or a mode to move it within the switch, and hover one and click its eye to hide it. Hidden ones stay in Settings, greyed, to bring back, and the toolbar closes up around them in Figma. It takes the place of the checkboxes for the modes to switch between.
- Open a group to hide its tools one by one, so it can lose its first tool and keep the rest. A group left with one tool loses its arrow, except Pencil while Lasso fill is on, which shows in the group after Pencil.
- Click a mode in the switch to arrange its own toolbar: Draw, Design, Motion and Dev Mode each keep their own. Draw's pen, brush and pencil move together and hide one by one, and with Effects on, its button moves and hides like the rest.
- Position, under Tools and modes, moves Figma's toolbar off the bottom of the canvas: to the top, a corner, or standing on end at the left or right, in the middle or at either end. Pick a place on the small canvas, or move between them with the arrow keys. Its icons stay upright, its menus and tooltips open away from the edge it's on, and the bar Figma shows over it for a selected image goes to the bottom beside it.
- Compact toolbar makes Figma's toolbar smaller, with its tools closer together.
- Mode switch shows Figma's modes side by side or in a menu, whichever Figma gave your account. Hidden modes and their order apply in the menu too.
- Agent button hides the Agent button Figma adds to the toolbar on some accounts.
- On accounts where Figma moved Actions' search into the toolbar, Ligma's Effects button shows again, development plugins show and turn up in searches, and the toolbar comes back to the bottom while Actions is open.
- Arranging the toolbar works again with Figma's latest toolbar, which put Move in a place of its own that stays first.
- The settings window is wider, and What's New's demos with it.

## 0.50.5 - 2026-12-21

- Settings > Figma Flags lists every experiment (A/B test) figma-flags knows, including those Figma isn't running for your account. You can set these too.
- An experiment that picks between versions has a menu of them, and one that takes any number or text has a field. Reset All, Export and Import cover them as well.
- An experiment that goes with a flag has its own row, which names the flag. Changing either one changes both.
- Experiments with nothing to set are at the end of the group, behind Show unavailable.

## 0.50.4 - 2026-12-21

- Settings > Figma Flags lists Figma's experiments (A/B tests) with no flag of their own in a group above the flags, with titles and descriptions from figma-flags.
- A flag that switches an experiment too names it in its row, and filtering by the experiment's name finds the flag.
- A question mark beside a title replaces the Guess and Likely tags. Hover it to see why the description isn't certain.
- A flag named like one of JavaScript's built-in properties can't leave the list empty or stop your changes from applying.

## 0.50.3 - 2026-12-21

- Settings > Figma Flags overrides Figma's experiments (A/B tests) too. An account in an experiment got its feature whatever the flag said, so turning off `one_agent_ergonomics` and `uxp_ai_agent_in_quick_actions` left Figma's agent toolbar in place. Now it goes, and flags already turned off take effect once files reload.
- Default shows what your account really gets, counting an experiment it's in.
- Experiments with no flag of their own are listed too, tagged Experiment, by their names in Figma's code.

## 0.50.2 - 2026-12-21

- Settings > Figma Flags can export the flags you changed, or every flag's value, as a JSON file, and import one back. Import also takes a Ligma `settings.json`.
- An imported flag is only marked changed where its value differs from Figma's own for your account, so importing every flag doesn't change them all.

## 0.50.1 - 2026-12-21

- What's New shows the main features of 0.50.0 as demos: changing a shortcut, keys another action already has, and switching a Figma flag.
- Settings > Figma Flags is shorter, and says up front that flags are experimental: many won't change anything you can see, and some can break features or stop files from opening.
- A flag whose description isn't certain is tagged Guess or Likely beside its title. Hover the tag to see why.

## 0.50.0 - 2026-12-21

- Settings > Keyboard changes the shortcut of any Figma action, and of Ligma's own: new, close and switch tabs, show Home or a tab by its place, reload, pin, copy a tab's link, open it in the browser or a window of its own, close other tabs, and open settings. Click a shortcut to change it, its × to remove it, or + to add one, then press the keys. An action can have several.
- Each action says where it is in Figma's menus and the other words Figma's Actions search finds it by, which the filter searches too. Filter with the keyboard button by pressing a shortcut to see what it runs, or show only what's changed.
- Keys another action has ask first: Keep Both runs every action on them, and Replace takes them off the other. A change applies at once, in open files too and in every editor that has the action, and Figma's menus and tooltips show it.
- Settings > Figma Flags switches Figma's feature flags, which turn its features and experiments on and off for each account. As on Chrome's flags page, each flag is Default, Figma's value for your account, or On or Off in its place, and On and Off hold even if Figma changes its value later. Reset All sets every flag back to Default.
- Each flag shows a title and what it does, from figma-flags (github.com/trelakor/figma-flags), which reads every flag Figma sends every few hours and writes them from Figma's own code. Descriptions that aren't certain say so, and why. Flags are grouped by area, and the filter finds them by any word of their title, description or name.
- Files take changed flags when they load, and Reload Files reloads the open ones. Flags are Figma's internal switches, so most do nothing visible, some only work for Figma staff, and some can stop files from opening.
- A file no longer stays stuck on Figma's loading screen when one of Figma's scripts or stylesheets fails to download. Ligma downloads it again, and if that keeps failing, or the loading screen sits for 3 minutes, reloads the tab, at most twice in 10 minutes.
- A tab's menu no longer stays on screen when its window loses focus, minimizes or moves, or when menus are opened quickly one after another.

## 0.49.0 - 2026-12-20

- Ligma adjustments, in Settings > Images > Adjustments, adds adjustments to image fills and strokes, in a section of their own under the sliders of Figma's image picker: Levels, Curves, Presence (Texture, Clarity, Dehaze), Sharpen, Vibrance, Hue/Saturation, Color Balance, Black & White, Photo Filter, Channel Mixer, Color Lookup, Selective Color, Vignette, Invert and Gradient Map. It's on until you switch it off.
- A change shows on the canvas as you drag, and the file gets it once you let go, each change its own undo step. The image is made again on your GPU, and the original is kept as a hidden paint right below it, so the layer stays a plain image fill anyone can edit, with or without Ligma. GIFs and 3D layers are left alone.
- Adjustments stack, and the image is made from the bottom of the list up. Drag one to change the order, hide it to see the image without it, or remove it.
- Each slider's value is a field: type in it, or drag across it or its name, as Figma's own. Hold Shift to move it ten times as fast.
- Color Lookup has 24 looks, and Load 3D LUT for a .cube, .3dl or .look file.
- `Ctrl+C` (`Cmd+C` on macOS) copies the adjustments you've picked, Shift-click to pick more than one, and `Ctrl+V` pastes them onto every image selected. Copy and paste adjustments carries them too.
- Everyone in the file with Ligma sees the adjustments left on an image and can carry on editing them, and undo puts them back as they were.
- Double-click a 3D layer to open its panel, where Figma started editing the image. With the panel open, selecting another 3D layer moves it there, as does duplicating the layer (`Ctrl+D`, `Cmd+D` on macOS, or Alt-drag), and a copy made mid-change takes that change.
- Undo no longer leaves a 3D layer's image hidden, which made the layer look empty.
- Frame colors show in Figma's newer layers panel again, where nothing was colored. Tint's wash now sits under the guides.
- With a custom interface font, cursor chat's bubble fits its text.
- A tab's preview card no longer stays stuck on screen on Windows after hovering tabs quickly, and a tab with a preview card no longer also shows a tooltip.
- On Linux, Figma opens on machines whose GPU can't run WebGL, such as virtual machines or broken drivers, with WebGL on the processor instead. It's slower there, and Ligma only does it where the GPU can't.
- On Linux, a build that wasn't installed from a package no longer replaces itself with the AppImage when it updates. Check for Updates says updates are off in it.

## 0.48.0 - 2026-12-18

- Ligma runs on Linux, on x86_64 and ARM64. It brings Chromium along, as Linux has no system webview that draws Figma's canvas fast enough. It runs natively on Wayland, and on X11, in frameless windows that move, resize and snap through the desktop. Tabs, split view, sign-in, themes, downloads, notifications, Discord, game mode and the image tools all work there.
- Linux releases come as an AppImage, a .deb (Debian, Ubuntu), an .rpm (Fedora, openSUSE) and an Arch package (Arch, Manjaro). `curl -fsSL https://www.useligma.com/install.sh | sh` installs the right one for your processor and distro. Each one updates itself, and the packages ask for your password to install an update. They need glibc 2.39 or later: Ubuntu 24.04, Debian 13, Fedora 40 or later.
- Settings > Appearance > Interface > Font swaps Inter, Figma's interface font, for any installed font or Google Font, across Figma and Ligma's own windows. Your designs' fonts, Figma's code font and the canvas keep theirs.
- 3D layers show their cube icon, and frame colors show, in Figma's newer layers panel, used in Design mode.
- Making a 3D layer's image again shows it when an earlier edit had left it hidden.
- A search on All in the Actions panel lists the matching development plugins too, where they only showed on Plugins & widgets.
- On macOS, switching back to a tab hidden for more than 5 minutes works with Effects on, where it could close Ligma.

## 0.47.0 - 2026-12-17

- Drop a GLB, glTF, OBJ, FBX or STL file on the canvas to place it as a layer showing the model, with its .mtl, .bin and textures. FBX files bring their meshes, materials and textures, binary or text, from 2006 on. The files a model names are found in its folder by themselves, and a downloaded .zip can be dropped as it is. The model is kept on the layer, so anyone with Ligma can edit it again; without Ligma it's a plain image.
- A dropped model's panel opens as it's placed, and Edit 3D in the image bar opens it again. Drag the preview to turn it, scroll to scale it, or focus it and use the arrow keys. 3D layers show a cube in the layers panel.
- Lights mode places each light: drag suns round the model and point lights through the scene, up to eight, each with its intensity, color and size. Presets set the lighting whole, from Studio and Soft to Sunset and Night, and Copy lighting carries it to another 3D layer.
- Standard is quick to draw. Enhanced draws as Blender's Eevee does, at about the same cost: soft shadows, contact shadows where parts touch and shade in the creases.
- Materials take a texture each, picked or dropped on their row, and a model's own textures can be turned off. Plain gives the colors and textures way to one color, and Glass makes the model clear or frosted glass. Highlights are Realistic, as light really reflects, or Stylized, as bright as Specular says. Shading can be Cel, in flat bands as a cartoon, Halftone dots, Sketch hatching, plasticine Clay whose lumps move the surface itself, with fingerprints, Warm & cool, or Unlit, as the textures were painted, with a shadow color of its own, and Ink draws a line round the outline and creases.
- Models without smooth normals, as STL files come, or saved with flat faces, are smoothed, keeping their sharp edges.
- Repeater can spread copies out to both sides of the original, mirrored, so arcs come out centered rather than leaning one way. Pick Both sides under Spread, or the new Centered preset for a row of cards fanned like a hand.
- Ligma effects stay editable after you make them into a component, where the effect went away from the Ligma Effects section and couldn't be changed. Removing or reordering effects keeps the component, so its instances stay too.
- Selecting an instance of that component lists its effects, and opening one takes you to the main component to change it.
- Removing, hiding or reordering effects keeps the layer they're made from, where it was swapped for a copy. Links, comments and instances of it stay.
- One undo takes back a whole remove, hide or reorder in Ligma Effects, or a change to an effect under others, where it took several and showed half-made layers on the way.
- Repeating a main component, or filling or scattering with one, makes instances of it rather than a new main component for every copy.
- Reordering Ligma Effects while an effect is open says to close it first, where the rows stayed in the dropped order though nothing changed.
- Saved plugins and widgets are back in the left sidebar and run from there again, after a Figma update hid them. Clicking a widget puts it on the canvas, and Remove takes a plugin off your saved list.
- Development plugins are listed in the Actions panel again, and its Development filter shows only them.
- Ligma's image tools show in the image bar for a selected image in free projects again, after another Figma update took them away.
- People on other pages show on the pages list again, and clicking one follows them.

## 0.46.5 - 2026-12-15

- Ligma's image tools are back in the bar above the toolbar for a selected image in free projects: Select object, Remove background, Vectorize, Heal, Upscale and Copy and Paste adjustments. Since a Figma update the bar showed only Figma's paid AI actions.

## 0.46.4 - 2026-12-15

- A Figma tab that runs out of memory reloads by itself, where it closed all of Ligma. It happened most in heavy use, such as AI tools working in a file.
- Upscaling an image works the first time after its model downloads, where it closed Ligma.

## 0.46.3 - 2026-11-26

- Exporting one image from inside a group saves just that image, where it asked for a folder and made a folder and subfolder with the image in it.
- Exports always keep their file type. Some saved as "All files" with no extension, so they couldn't be opened or previewed.

## 0.46.2 - 2026-11-21

- Signed out, Home takes you to Figma's login page, where it showed an empty page that couldn't load anything. Once you're signed in, it goes back to Ligma's home page with your files.

## 0.46.1 - 2026-11-21

- Ligma starts on a fresh Windows again, where it stopped with "MSVCP140_1.dll was not found". The installer now brings the Microsoft C++ runtime files it needs.

## 0.46.0 - 2026-11-18

- The Windows installer has its own window in place of the old setup wizard, drawn as a Figma canvas: a selected frame your cursor drags wider as it installs. It follows Windows' light or dark mode.
- A first install walks you through it: a welcome with a desktop shortcut checkbox, the install, a theme to start with, and Open Ligma. Reinstalls go straight through and open Ligma by themselves, and updates install as before.
- The macOS disk image opens on a Figma canvas too, with Ligma selected and a prototype arrow to Applications.

## 0.45.0 - 2026-11-17

- Effects, in Settings > Editor > Toolbar, adds a button after Actions in Figma Design's toolbar with 32 effects made right in the file, through Figma's plugin API, so there's no plugin window. What they make shows on the canvas as real layers while you change it, Cancel takes it away and Apply is one undo step. It's off until you switch it on, and nothing of it loads while it's off.
- The library is a searchable grid of each effect pictured at work, with All, Raster, Vector and Favorites tabs. Each effect's panel has a preview, presets and Figma's own sliders, fields and color picker.
- Repeater repeats a layer along a trail, around a ring or in a grid. Disintegrate breaks it into pieces and throws them, as After Effects' Shatter does, Thanos snap included, and Bitcrush pixelates, posterizes and glitches it.
- Picture effects remake a layer from its own pixels: Dither, Halftone, Modulate, Chromatic Aberration, Fisheye, Liquify (with brushes you paint on the canvas), Displace, Motion Blur, Glow, Shadow, Reflection, Rim Light, Glitter, Sticker, Screen and Shape Fill. Those that spread past the layer can crop to its bounds.
- Vector effects only move points and paths, so what they make stays vector: Warp, Scatter Brush, Pattern Brush, Extrude 3D, Long Shadow, Outline Stack, Blend, Roughen, Pucker & Bloat, Round Corners and Envelope. Polar Coordinates and Kaleidoscope work on vectors and pictures.
- A Ligma Effects section under Figma's own Effects lists a layer's effects to edit, hide, reorder or remove. Effects stack, and changing one under others makes those above it again.
- Moving, turning or resizing a result or its original while an effect's open carries on from where it is now. Extrude 3D and Long Shadow can follow their original as it changes.
- Scatter Brush, Pattern Brush and Shape Fill show their path or shape in the preview before anything's added, and Use selected swaps it without reopening the effect.
- After an update, Ligma shows what's new in it, with short demos of the main features and buttons to switch on those that start off. Settings > What's New has every release's notes.

## 0.44.0 - 2026-11-14

- Color frames, in Settings > Editor > Layers, colors each frame in the layers panel, with a guide in its color down everything inside it, so you can see where each one starts and ends. Pick Rainbow or a palette: Sunset, Ocean, Forest, Aurora, Candy or Ember. Tint rows also washes each row in its frame's color, hover and selection included.
- Settings has a search box, and its pages are regrouped into General, Editor, Images and AI Tools, with shorter descriptions.
- Ligma keeps where you were in each file across restarts, and a crash while saving no longer loses your tabs.
- Upscale reads images in fewer, larger tiles on your graphics card, so it's faster and uses less of the card, and picks Photo or Illustration for each image by how it looks. Its cancel button works while it's still picking.
- Heal no longer shows heals you've undone while a new stroke is healing, and tells you if the image changed and needs healing again.

## 0.43.1 - 2026-11-13

- Icons only in the image bar hides the buttons' names again.

## 0.43.0 - 2026-11-13

- Heal in the image bar paints out spots, blemishes, stray objects or text in an image, on your computer. Scrub evens a spot out from what's around it instead, for text or marks on smooth surfaces. `[` and `]` resize the brush.
- Upscale in the image bar makes an image 2 or 4 times as large and sharper, on your graphics card where it can, on Windows and on Macs with Apple silicon. Pick Fast, Photo or Illustration, and compare before and after on the canvas before you apply it. Each model downloads the first time you use it.
- Icons only in the image bar, in Settings, shows the image bar's buttons as icons with their names as tooltips.
- Each team in Home has a page of its own, opened from Settings in the team's menu: its people and their roles, its projects, its plan and seats, its settings for AI, UI kits and libraries, and transferring or deleting it, each in a window of its own.
- You can make a team member an admin, also on Starter and Professional teams, and change their role from the team's page or window.
- Inviting people to a team suggests people as you type their email, and team members' emails are blurred until you click them.
- A team's projects are listed by most recent, in a grid or a list, with larger cards. The Starred page has a larger grid too.
- The Starred row on Home slides sideways when there are more files than fit. Swipe it, use the arrows on its edges, or hold a file near an edge while reordering.
- Home goes back and forward with your mouse's side buttons, Alt+Left and Alt+Right (Cmd+[ and Cmd+] on a Mac) or a sideways swipe.
- Folder colors are brighter and easier to tell apart.
- Eight new app icons: Glacier, Chroma, Petal, Sherbet, Lullaby, Scribe, Interface and Ligmerity.

## 0.42.3 - 2026-11-13

- On macOS, an empty tab preview card no longer stays in the middle of the screen, and hidden tab menus and emoji pickers no longer come back when you switch back to Ligma.

## 0.42.2 - 2026-11-13

- A tab waking from sleep or reloading keeps its name instead of showing "Figma" or "Loading…", and shows a spinner as its icon until it has loaded.

## 0.42.1 - 2026-11-13

- Ligma no longer quits when macOS ends a background tab to free memory. The tab reloads when you select it.

## 0.42.0 - 2026-11-13

- Settings in Home's account menu opens a Settings window for your Figma account, like the one on Figma's home page. Change your photo, name, role, language, community handle, email notifications and password, and manage your sessions, access tokens and connected apps. The command palette opens each of its tabs.
- Log out logs out of the account you're on, and Switch account shows names only.
- Email and IP addresses in Home, the account menu, the inbox and the Settings window are blurred until you click them. Toasts no longer show email addresses.
- Files open where you left them, at the same page, position and zoom, also after a tab sleeps, reloads or comes back from your last session. This now covers Design and FigJam files, and the setting to turn it off is gone.
- Discord only offers a party in files someone else can edit.
- A tab preview no longer leaves an empty card on screen.
- The tab bar keeps its colors on Home in dark mode.
- Ligma MCP shows only on the Design tab of the right panel, not on Prototype.

## 0.41.0 - 2026-11-12

- New tabs no longer flash white while they load. They open in the color of Figma's loading screen, in your color theme.
- Figma's loading screen takes your color theme too.
- Files load with Ligma's logo in place of Figma's, animated the way Figma's is. It keeps moving smoothly while Figma is busy loading, and doesn't start over partway through.

## 0.40.2 - 2026-11-12

- The faces of people in a file update as they come and go, also after the connection to Figma drops, and on starred files. They sit in the preview's corner at every size.
- The sidebar uses Figma's own icons.
- The account menu follows Figma's: its order and its icons, with other accounts one click away.

## 0.40.1 - 2026-11-12

- Ligma's home page no longer flickers as files, counts and previews come in. Only the part that changed is drawn again, and what you're looking at stays where it is.
- The selection box ends when you let go anywhere, over the sidebar too, and keeps going if the page updates while you draw it.
- The focus ring shows only once you move around with the keyboard, and isn't cut off on the first row of a section.

## 0.40.0 - 2026-11-12

- Ligma's own home page is now on, in place of Figma's file browser in the Home tab. It loads none of Figma's home page, so it opens faster. Home shows your starred files first, then suggested projects and files, then your latest files. Recents, Shared with you and Drafts sit in the sidebar with your teams. Turn it off, or pick the page it opens on, in Settings > Features > Home.
- Starred files keep the order you put them in. Pick one up and drop it where you want it.
- A file's preview shows who has it open right now.
- Each team opens to its projects, Drafts and Trash, all counted at once. Its Trash is the team's trash in Figma, where files can be restored or deleted for good.
- Search with Ctrl+K finds files, projects and actions. The bell next to your name opens Figma's notifications.
- The menu under your name works like Figma's: change theme, open settings, switch accounts, add one or log out. Turning Ligma's home page off keeps you on the same account.
- Right-click a file tab and choose Add Emoji to put an emoji in front of the file's name, which then shows as its tab icon. Clicking the icon of the tab you're on opens the picker too.
- In a file others have open, the pages list shows who's on each page. Click a picture to follow them.

## 0.39.0 - 2026-11-11

- New app icons in Settings > App Icon. Colorways adds Slate, Blush, Tangerine, Retro, Matcha, Cobalt, Prism and Mocha, and Ligma Dark on Windows. macOS already turns Ligma's own icon dark with your icon style.
- A new Seasonal collection has Fireworks, Sweetheart, Bloom, Harvest and Festive, along with Pool, Pumpkin and Snowfall from Playful.
- Playful adds Balloon, Doodle, Knit and Buddies.
- Gilded is redrawn in polished, brushed gold. Gilded and Holo no longer have a frame, and their logos are the size of the other icons'.

## 0.38.0 - 2026-11-10

- AI tools now connect to your files through Figwright instead of Figma MCP Bridge. They can also make components and variants, variables and styles, boolean shapes, and PDF and video exports, and two AI tools can work in two files at once. Press Update next to each AI tool in Settings > Plugins > AI tools, then restart it. Figwright needs Node.js 20.19 or later.
- Ligma MCP takes the place of Figma's MCP section in the right panel. It shows whether the file is connected and what AI tools did in it, newest first, and selects the layers a call touched. It collapses, and sits under the layer's heading while something is selected.
- Ligma MCP is now on by default, including for anyone who had it off. Turn it off in Settings > Plugins > AI tools.

## 0.37.0 - 2026-11-10

- Lasso fill, under Pencil in Figma Design's Creation tools menu, fills what you draw around with color, as Procreate's lasso fill does. The loop is smoothed into a vector, with fills and strokes set from the panel on the right, color styles and variables included. Turn it off in Settings > Features > Toolbar.
- Settings > Plugins > AI tools finds the AI tools on your computer, like Claude Desktop, Codex, Cursor, Visual Studio Code, Windsurf, Gemini CLI and Antigravity, and adds Figma MCP Bridge to each with a switch. Claude Code gets a Copy Command button.
- Tabs always fit their titles. When the tab bar is full they shrink in step, instead of all turning the same width.
- Saved plugins and widgets show in the left rail again. A Figma update had hidden them.

## 0.36.0 - 2026-11-10

- Your Discord status shows the app icon you picked in Settings > App Icon, instead of always Ligma's logo.

## 0.35.2 - 2026-11-10

- On macOS, Use Ligma's icon puts Ligma's own icon back in the Dock right away. Before, the Dock kept the icon Ligma had when it opened.

## 0.35.1 - 2026-11-10

- On Windows, the app icon you pick now shows on Windows 11's taskbar, pinned or not, and on Ligma's Start menu and desktop shortcuts, even while Ligma is closed. Before, it only showed in the window preview.
- On Windows, picking an icon no longer hides the settings window's taskbar button on taskbars like Start11.

## 0.35.0 - 2026-11-10

- What shows in Figma's bell now also shows as a desktop notification: who it's from, what happened and where, with the comment's text. Click one to open it in Ligma. Nothing shows for the file in front while you're in Ligma. Turn them off in Settings > Features > Notifications.
- On Windows, a new app icon shows on Ligma's pinned taskbar button right away, without relaunching Ligma.
- On Windows, Ligma's own icon in Settings > App Icon has the same rounded corners as the others.

## 0.34.0 - 2026-11-10

- Settings > App Icon swaps Ligma's icon for one of 32 others in four collections: Colorways, Materials, Graphic and Playful. On macOS it shows in the Dock and on Ligma.app, so Finder and Launchpad show it too. On Windows it shows on the taskbar and in Alt+Tab while Ligma is open. Use Ligma's icon puts the original back.
- Ligma's macOS icon follows macOS 26's dark, tinted and clear icon styles.
- AI tools can read and edit the files open in Ligma through Figma MCP Bridge, without the monthly limit on Figma's own MCP server and with no plugin to run in Figma. Turn it on in Settings > Plugins > AI tools, where Copy JSON and Copy Command add the server to your AI tool. It works in files you can edit, and `run_script` is refused.
- Game mode: while a game is in front, every tab sleeps and Ligma gives its memory back to the game. Tabs on screen reload when you come back. Turn it off in Settings > Tabs & Memory > Game mode.

## 0.33.0 - 2026-11-05

- Once an update has downloaded, an Update now button shows in the tab bar (before Settings on Windows, after the traffic lights on macOS) to restart into it. Only an update ready just after launch also asks in a prompt, so Ligma no longer comes to the front when it finds one in the background.
- Ligma checks for updates every hour instead of every 6 hours.

## 0.32.0 - 2026-11-02

- Color contrast is gone from the color picker, as Figma now shows contrast in its own. Settings > Features > Colors goes with it.

## 0.31.0 - 2026-11-01

- A file comes back where you left it faster after its tab sleeps, is reloaded or is reopened, and keeps its mode but no longer its tool. Settings > Tabs > Remember where you were in files turns it off.
- Settings > Tabs > Split view turns split view off. Under it, turning off Share panels and toolbar gives each file its own panels and toolbar in its half of the window.
- In split view, the bar above the toolbar for a selected image no longer cuts out a box over the other half, and Ligma's Recolor and Select object bars show in full over both halves.

## 0.30.0 - 2026-11-01

- Drag a tab out of the bar to give it a window of its own, or onto another Ligma window's bar to move it there. The file carries on where it was, without reloading. A tab's menu also has Move to New Window.
- Split view: right-click a file tab and choose Split View, or drag a file tab over either half of the canvas, to work on two files side by side under one set of Figma's panels. Click in a half to switch to it, and drag the divider to resize them. End Split View in either tab's menu ends it.
- Drag a selection from one half of a split view into the other to move it to that file, frames included.
- A file comes back where you left it after its tab sleeps, is reloaded or is reopened from last time: the same page, position and zoom, mode and tool.
- Select object's Erase, or Delete, cuts what's picked out of the image, with the same edge as Isolate. The original stays under it, hidden, as one undo step.
- The X on Figma's toast cancels Remove background, Vectorize and Select object, and cancelling a model download stops the jobs waiting on it.

## 0.29.0 - 2026-10-30

- Select object's Isolate keeps a crisp edge: where the model was unsure, it no longer leaves the background faintly showing in a grid pattern or makes what's picked slightly see-through, and the new layer is cropped to what's picked.
- A brush in Select object's bar paints in what it missed, or paints out what it overshot. `[` and `]` resize it.
- A lasso picks what's drawn around, or takes it away.
- New, Add and Take away buttons in the bar do what clicking, Shift-clicking and Alt-clicking (Option-clicking) do, and Shift and Alt still work.
- Expand moves the edge out by a number of pixels, or in when it's negative, without fading it, and Feather softens it.

## 0.28.0 - 2026-10-30

- Select object in free projects: Ligma's own Select object takes the place of Select area in the bar above the toolbar for a selected image, and picks out objects in it as Photoshop's Object Selection does. Point at an object to see it outlined, click to pick it, Shift-click to add another, Alt-click (Option-click) to take one away, or drag a box around one. Ctrl+Z (Cmd+Z) undoes picks while it's open. Isolate, or Enter, puts what's picked in a new layer right above, cropped to it and transparent around it, as one undo step, leaving the image alone. Settings > Features > Images.
- It runs on your device with SAM 2.1, which Ligma asks before downloading (74 MB) the first time. Settings > Features > Images > Object model downloads it ahead of time or removes it. Windows and Macs with Apple silicon on macOS 14 and later.

## 0.27.0 - 2026-10-30

- Vectorize in free projects: Ligma's own Vectorize joins the bar above the toolbar for a selected image, after Remove background, and runs on your device on Mac and Windows with nothing to download. It traces the image into flat-colored vector shapes in a frame right under the layer, which is hidden, as Figma's does, as one undo step. Edges follow the image and antialiasing is split halfway, so logos keep their own colors with clean outlines, and photos become flat tones without halos. Settings > Features > Images.
- After vectorizing, a bar like Figma's recolors the shapes in full color, grayscale or black and white, and merges them down to fewer colors, those that look most alike first. Each change is an undo step.

## 0.26.0 - 2026-10-29

- Remove background keeps the original image: its fill stays, hidden, under a new fill with the cut-out, so showing it again brings the background back.
- A white shimmer runs over each layer while its background is removed, as with Figma's own.
- Settings > Features > Images > Background model downloads the model ahead of time, shows its size and removes it.
- Macs with Apple silicon can remove backgrounds with BiRefNet, the model Ligma uses on Windows, instead of Apple's Vision. Settings > Features > Images > Use BiRefNet instead of Vision. Off by default.
- Windows: Remove background no longer asks where to save a text file and then stalls.

## 0.25.0 - 2026-10-29

- Remove background in free projects: Ligma's own Remove background takes the place of Figma's in the bar above the toolbar for a selected image, and runs on your device. On macOS 14 and later it uses Apple's Vision, as Preview does. On Windows it runs the BiRefNet model, which Ligma asks before downloading (224 MB) the first time. The image is replaced with the cut-out as one undo step, keeping its crop and adjustments. Settings > Features > Images.
- Copy as code without Dev Mode: Copy/Paste as > Copy as code in the right-click menu offers Tailwind, Tailwind (all layers) and React on every plan, in place of the ad for Dev Mode, in files you can edit. Settings > Features > Code.
- Color contrast: the color picker of a text layer, shape or vector can show a solid color's WCAG contrast against what's behind the layer, under the hex field, with lines on the color square where it starts to pass AA and AAA. Settings > Features > Colors. Off by default.
- Figma Specs open in their own tab, with their own icon and color, show on Discord, and take the theme's accent.
- Plugin and widget icons in the left rail that fail to load at first are tried again.
- Windows: the image bar's adjustments buttons and the hiding of AI actions in free projects now work. On both platforms, the adjustments buttons hide while cropping.

## 0.24.0 - 2026-10-29

- Image adjustments: copy the sliders of an image fill or stroke (Exposure, Contrast, Saturation, Temperature, Tint, Highlights and Shadows) and paste them onto other images, keeping each image. With the image picker open, Cmd+Shift+C (Ctrl+Shift+C on Windows) copies, and Cmd+Shift+V (Ctrl+Shift+V) pastes onto the selected layers. Copy and Paste are also in a menu by the picker's Rotate button, on a right-click on the sliders or an image's row, and after Crop in the bar above the toolbar. Paste goes to the image whose row is highlighted, or else each layer's top image fill, as one undo step. Settings > Features > Images.
- AI actions in free projects: in files from a free project, the bar above the toolbar for a selected image hides Select area, Remove background, Edit with prompt and More. Settings > Features > Images turns it off.
- Toolbar modes: Settings > Features > Toolbar chooses which of Draw, Design, Motion and Dev Mode the switch on the right of Figma Design's toolbar offers. Right-click the switch to change them there.
- Settings has a new Features page for the toolbar, layers, images and home page options, and Appearance now starts with interface scale.
- Discord: Settings > Discord > Invites > Ask me about join requests can be turned off, leaving requests to Discord.
- macOS: Cmd+Z and Shift+Cmd+Z now go to Figma, and undo and redo text in text fields such as a layer being renamed.

## 0.23.1 - 2026-10-25

- With Figma's Open links in desktop app preference on, links and files now open in Ligma instead of the Figma desktop app. The preference no longer shows in the Figma logo's menu.

## 0.23.0 - 2026-10-25

- Classic home page: Settings > Appearance > Home keeps Figma's classic file browser on accounts where Figma is trying its newer layout (a plan in the top-left menu, the sidebar and lists scoped to one plan). Off by default.
- Actions menu: Settings > Plugins > Actions menu > Open on Plugins & widgets opens Figma's Actions menu on that tab rather than All. Off by default.
- The Figma logo's menu no longer shows Back to files or Open in desktop app.
- With a theme, the selection box you drag across Home's files takes the theme's color, like its outline already did.
- Home's Design, FigJam and Slides buttons keep their white icons in light mode, as in Figma.
- Closing the main window now closes Settings too, so Ligma quits instead of staying open.
- macOS: restarting after an update opens Ligma in its Dock icon instead of adding a second one.

## 0.22.0 - 2026-10-25

- Tab previews: point at a tab to see a card with how it last looked, its name and product, and whether it's asleep, like the Figma desktop app. Previews show only the canvas, without Figma's panels and toolbars. Settings > Tabs > Preview tabs on hover turns them off.
- Layer previews: Settings > Appearance > Layers > Show layer previews puts a small picture of each layer in the layers panel in every mode, as Figma does only in Draw mode. Each mode keeps its own tools and right sidebar. Off by default, since large files may feel slower; turning it on reloads files already open, each when you next look at it.
- Hide a file from Discord: right-click its tab and choose Hide File on Discord, and while it's open Discord shows "a file" instead of its name and where you are. Show File on Discord undoes it. With Hide files by default (under Show file name), every file is hidden until you show it from its tab's menu.

## 0.21.0 - 2026-10-25

- Saved widgets in the editor's left rail, next to your plugins. Click one to put it on the canvas; right-click for View details and Remove.
- Every plugin saved to your Figma account now shows in the rail, as in Actions > Plugins & widgets. Some newer saves were missing before.
- Settings > Plugins > Left rail shows or hides plugins and widgets there. With both off, the rail's separator goes too.

## 0.20.0 - 2026-10-25

- Tab shortcuts on Windows, as on macOS: Ctrl+T opens a new tab, Ctrl+W closes the tab, and Ctrl+Tab and Ctrl+Shift+Tab switch tabs. They work in Figma, the tab bar and Settings, where Ctrl+W closes the window instead.
- A cleaner README, with the details moved to docs/FEATURES.md, docs/MEMORY.md and docs/DEVELOPMENT.md.

## 0.19.0 - 2026-10-25

- Your plugins in the editor's left rail, under Figma's own buttons: development plugins, then every plugin saved to your Figma account, each with its icon. Click one to run it, or to pick from its commands if it has some.
- Right-click a plugin there for its menu, like its … menu in Actions > Plugins & widgets: View details and Remove for saved plugins, Remove for development plugins.
- Hold Ctrl and drag a plugin to move it. The order is kept for every file; newly saved plugins come first.

## 0.18.0 - 2026-10-25

- Number fields in Settings scrub like Figma's: drag one right to raise its value or left to lower it, with Shift in steps of 10. Click without dragging to type in it as before.

## 0.17.1 - 2026-10-25

- Fixed a pixel-wide white or black line beside the layers or properties panel at some interface scales.

## 0.17.0 - 2026-10-24

- Color scheme and themes in Settings > Appearance. Pick System, Light or Dark for Figma and Ligma together (it takes the place of Figma's own Theme setting), and a color theme for each mode: Figma's own colors, or Grove, Lagoon, Ocean, Midnight, Iris, Rose, Ember or Amber.
- A theme tints Figma's panels, toolbars, menus and buttons and gives every editor's brand color its accent, in Design, FigJam, Slides, Buzz, Sites, Make and Dev Mode. The tab bar, tab menu, prompts and settings window follow right away. Product colors, like the Design and FigJam icons on Home, stay.
- On the canvas, selection, rulers and labels take the theme too. Your designs don't: new shapes and frames get Figma's usual fills.
- In light mode, Figma's menus and tooltips are light, in every theme.

## 0.16.0 - 2026-10-24

- Development plugins: import a Figma plugin from your computer by its manifest.json, like the Figma app's Import plugin from manifest…. Settings has a Plugins page to import them, switch them on or off and remove them.
- Plugins that are on show in Figma's Actions panel under Plugins & widgets, marked Development, with their commands, Remove in their … menu and a Development filter that lists only them with Import from manifest…. Arrow keys and Enter work on them like on Figma's own rows. They aren't sandboxed like in the Figma app, so only import plugins you trust.
- Fixed community plugins on Windows failing to start with "An error occurred while loading the plugin environment".

## 0.15.2 - 2026-10-24

- If Windows won't start an update's installer (security software such as Smart App Control can block it), Ligma no longer stays open in the background with no window. It restarts and says the update failed, with the download page to install it by hand.

## 0.15.1 - 2026-10-24

- Fixed the Figma Design switch in Settings > Discord turning itself off whenever another setting changed. If it's off, switch it back on once.
- Where you are in the file now only shows on Discord with the file's name. Its switches sit under Show file name in Settings and turn off with it.

## 0.15.0 - 2026-10-24

- Settings has a page for each category: Appearance, Tabs & Memory, Discord and About.
- New interface scale setting (Settings > Appearance) zooms Figma, the tab bar, menus, prompts and Settings together. − and + step through the usual zoom levels.
- Prompts, such as join requests, update ready and errors, are drawn in Figma's style instead of as Windows message boxes, and open centered over the window.
- The tab menu is light or dark with the editor.
- On Windows 11, Ligma's menus, prompts and Settings have no accent-colored border, just a soft shadow.

## 0.14.0 - 2026-10-24

- Your Discord status shows where you are in the file under its name: the page in Figma Design and FigJam, the slide in Figma Slides or while presenting ("Slide 3 of 12", or the frame of a prototype), the chat in Figma Make, the asset in Figma Buzz ("Asset 2 of 5") and the webpage in Figma Sites. Each Figma product has its own switch in Settings, all on by default.
- The selected tool shows on Discord only as its icon, named when you hover it, instead of also taking up a line of text.
- Figma Buzz tabs show Buzz's pink party popper, Figma Make tabs show Make's silvery pinwheel, and Figma Sites tabs are Sites' deep purple.

## 0.13.1 - 2026-10-24

- Hovering Ligma's logo on your Discord status shows the version of Ligma you're using.

## 0.13.0 - 2026-10-24

- Report a problem from Settings (or Help on macOS). It opens a GitHub issue filled in with Ligma's version, your system and the end of Ligma's log, for you to check and submit. Nothing is sent otherwise.
- Ligma keeps a log, `ligma.log`, of updates and errors. It holds no Figma file names or links.
- Error dialogs offer to report the problem, and if Ligma ran into a problem last time, it offers to report it on the next launch.
- Settings has an About section with Ligma's version and Check for Updates, now on Windows too.

## 0.12.1 - 2026-10-24

- If an update can't be installed, Ligma says why and offers to download it, instead of restarting as the old version. A failed update is offered again from Check for Updates…, and one that fails while quitting is reported on the next launch.
- Windows releases ship only the `-setup.exe` installer. The `.msi` is gone.

## 0.12.0 - 2026-10-24

- New Discord setting, Invites to files (off by default): Discord friends can join the file you have open. Invite them from the + menu in a Discord chat, or accept when they ask to join from your profile. It opens in their Ligma, starting it if needed, and Figma shows it to them if they have access. Your status shows how many people are in the file.
- Ligma's logo on Discord sits on a white rounded tile, like the app icon.

## 0.11.7 - 2026-10-24

- FigJam, Figma Make, Figma Buzz and Figma Sites tabs no longer end in the product's name, in the tab bar or on Discord.
- Discord Rich Presence reads "Designing in", "Jamming in" and so on before the file's name. Presenting still reads "Presenting".

## 0.11.6 - 2026-10-24

- Redesigned Settings in Figma's style, with its own title bar, Figma's switches and number fields, and Figma's light or dark theme. Esc closes it.
- Right-clicking a tab opens a menu in Figma's style that follows Figma's theme, instead of the system menu. Arrow keys and Enter work in it.
- Discord Rich Presence says what you're doing in each Figma product: Designing, Jamming in FigJam, Decking in Slides, Generating in Make, Buzzing in Buzz, and Page-building in Sites.

## 0.11.5 - 2026-10-23

- Presenting a file that's already being presented goes back to its presentation tab instead of opening another.
- Prototype tabs no longer show a ▶ before the file name, since their icon is already a play button, and Figma Slides tabs no longer end in "Figma Slides".
- Discord Rich Presence shows "Presenting" and the file's name while you present from Figma Design or Figma Slides.

## 0.11.4 - 2026-10-23

- Present in Figma Design opens the presentation in a new tab, like in a browser, instead of in place of the file.
- Present in Figma Slides works. It did nothing before.

## 0.11.3 - 2026-10-23

- The selected tool's icon in Discord Rich Presence is sharper. Ligma now uses icons uploaded to its Discord application instead of small images hosted on GitHub.
- Ligma is now MIT licensed. The installers include the license and the licenses of the open source software Ligma uses.
- New Terms of Service and Privacy Policy. Ligma collects nothing; the Privacy Policy explains what Discord Rich Presence shares.

## 0.11.2 - 2026-10-23

- Add account in Figma's account menu now works on Windows. It opens Figma's sign-in page in a new tab, where Continue with Google signs in the same way as the first time and then shows the added account.
- Links Figma opens in a new window, like Add account, no longer do nothing on Windows.
- Signing in with Google finishes in the page you started from, like in the Figma desktop app, and says so if Figma doesn't accept it.

## 0.11.1 - 2026-10-23

- Continue with Google now finishes signing in. In 0.11.0 the approval in your browser went to the Figma desktop app, or nowhere, instead of back to Ligma.
- On macOS, the approval page opens in a sign-in sheet that uses your Safari sign-in, and works alongside the Figma desktop app.
- On Windows, the approval page opens in your browser. Without the Figma desktop app installed, Ligma also opens Figma's "Open in desktop app" links in a tab. With it, Ligma takes over those links only while you sign in, then hands them back.

## 0.11.0 - 2026-10-23

- Continue with Google now works. Ligma opens Figma's approval page in your browser, where you sign in with Google and approve, then brings the sign-in back to the tab you started from. Google doesn't allow sign-in inside embedded webviews, so this is how the Figma desktop app does it too.
- On Windows, opening Ligma again brings the open window forward instead of starting a second copy.

## 0.10.0 - 2026-10-23

- New Discord Rich Presence settings: Show file name (when off, Discord says "Editing a file") and Show selected tool (when off, the tool's name and icon are hidden).
- On Windows, the Home tab now takes its width from Figma's left sidebar, so it lines up at any display scaling.
- The Settings window is tall enough for all its options again. It no longer reopens at a size saved by an older version.

## 0.9.0 - 2026-10-23

- New Settings button on Windows, next to the minimize button. It opens the same Settings window as Ligma > Settings… on macOS.
- Files whose names start with an emoji now show that emoji as their tab icon on Windows too.
- On Windows, the Home tab lines up with Figma's left sidebar, and its divider continues into the sidebar's border.

## 0.8.0 - 2026-10-23

- Right-click a tab to pin or unpin it, copy its link, open it in your browser, reload it, or close it, the other tabs or all tabs. Home's menu has Copy Link, Reload and Close Other Tabs. Close Other Tabs keeps pinned tabs.
- Pinned tabs sit right after Home and show only their icon.
- Drag tabs to reorder them. Pinned tabs move among themselves, the others among themselves.
- New setting, Reopen tabs from last time: brings back your tabs, pins and the tab you had open. Only that tab loads; the others load when you select them.
- Ligma > Check for Updates… checks right away.
- A file whose name starts with an emoji shows that emoji as its tab icon.
- The Figma Design tab icon's pen nib is angled like Figma's.
- "Open in new tab" on Home now opens the file in a new Ligma tab.
- Fixed a crash on macOS 27 when closing a tab or when a tab went to sleep.

## 0.7.0 - 2026-10-23

- Exporting several images at once saves them into a folder you choose, like the Figma desktop app, instead of as a zip. Files already in the folder are kept: new ones get a " (2)" suffix.

## 0.6.1 - 2026-10-23

- Discord Rich Presence now shows the blue tool icon while Ligma has focus. It showed the grey one whenever a file was open.

## 0.6.0 - 2026-10-23

- New Settings window on macOS: Ligma > Settings… (Cmd+,). Changes to tab sleep, the hidden-tab limit, reload snapshots and Discord Rich Presence apply at once, without a restart.
- Discord Rich Presence shows the selected tool's icon: blue while Ligma has focus, grey otherwise. Text on path, Annotation and Measurement are now detected too.
- Figma downloads ask where to save, like a browser, instead of being dropped.
- Release notes now come from this changelog.

## 0.5.0 - 2026-10-23

- Ligma now updates itself. On launch and every 6 hours it checks for a new release, downloads it in the background and offers to restart. Choose Later and it installs when you quit. Your sign-in and settings stay.
- Updates are signed and verified before they're installed.

## 0.4.0 - 2026-10-23

- Less memory on macOS: hidden tabs sleep after 10 minutes while macOS warns of memory pressure, and at once when pressure is critical.
- Tabs hidden for 5 minutes are now frozen on macOS too, saving CPU.
- New `maxHiddenTabsLoaded` setting limits how many hidden tabs stay loaded. Home goes to sleep first.
- New `reloadSnapshots` setting (macOS): a file tab waking from sleep shows its last image until Figma has drawn the file.
- The traffic lights are centered on the tab bar, which is now 38px tall.
- Tab hover now clears when the mouse leaves the tab bar.
- Added `scripts/measure-memory.sh` to measure memory use on macOS.

## 0.3.0 - 2026-10-23

- Discord Rich Presence shows Ligma, the open file and the selected tool. Turn it off with `"discordRichPresence": false` in `settings.json`.
- Figma Make and Sites previews (`*.figma.site`) stay in the page on macOS instead of opening in the browser.

## 0.2.1 - 2026-10-22

- New Ligma icon on Windows.

## 0.2.0 - 2026-10-22

- Background tabs give memory back. On Windows a hidden tab's memory is trimmed at once and the tab is frozen after 5 minutes. On all platforms a tab hidden for 30 minutes goes to sleep and reloads when selected (`sleepTabsAfterMinutes` in `settings.json`).
- Freezing and sleeping are skipped while offline or while Figma has unsaved edits.
- Added `scripts/measure-memory.ps1` to measure memory use on Windows.

## 0.1.1 - 2026-10-22

- Local fonts work on Windows. Ligma also starts Figma's font helper on Windows when it isn't running.

## 0.1.0 - 2026-10-22

- First release: Figma in the system webview, with a Figma-style tab bar, theme-matched colors and local fonts through Figma's font helper. Builds for macOS (universal) and Windows.
