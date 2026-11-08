# FOMOD installers

Many Nexus mods are installers, not folders: an archive with `fomod/ModuleConfig.xml`
asks questions (which build for your game version, which texture size, which
patches) and installs only the answers. Loom reads these installers and answers
them itself:

1. options you name in `choices` are taken as given;
2. otherwise the installer's own recommendations are evaluated against the
   game's version, the files already installed and earlier answers (for a
   script extender mod: the build for your game version);
3. otherwise the option whose text matches the game's version, store or name,
   or the installed body (an option named "CBBE Body" when CBBE or 3BA is
   installed, "UNP" when BHUNP is);
4. otherwise the first option, and the group is reported as **guessed**.

Every install result has a `fomod` section: `chosen` (`Group: Option (why)`),
`guessed`, `unused_choices`, `missing` (files the installer lists that the
archive lacks) and `warnings`. Read it. Nothing else needs checking.

## When a group was guessed

Only then does the answer matter to the user. Look at the options:

`loom_fomod_options` (archive path, or `mod` for an installed mod) returns the
steps, groups and options with the installer's descriptions, how each fits the
game (`fit`), and which are selected. Decide from those descriptions and the
user's goals (texture size for their GPU, a patch for a mod they have), then
install again with the answers:

```
loom_mod_reinstall   game=skyrimse  name="Some Mod"  choices=["2K textures", "Patch > Some Other Mod"]
```

`choices` are option names (case-insensitive; a unique part of the name is
enough). When the same name exists in several groups, write `Group > Option`.
A group that takes one option and gets two, an option that doesn't exist, or one
the installer marks not usable here, is an error that says what to change.
`loom_fomod_options` with `choices` previews the result without installing.

Groups you don't mention keep their automatic answer, so list only what you
want to change.

## What not to do

- Don't unpack the archive and copy folders: that reproduces the old failure
  (only the first folder installed, every variant at once, the wrong build).
- Don't pass `no_fomod` unless the installer itself is broken; the result then
  warns `the FOMOD installer was ignored`.
- Don't guess answers the doctor can verify: after installing, `loom_doctor`
  reports DLLs built for another game version.
