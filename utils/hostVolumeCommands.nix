lib: script:
let
  physicalLines = lib.splitString "\n" script;
  logicalLines = lib.foldl' (
    acc: line:
    if acc != [ ] && lib.hasSuffix "\\" (lib.last acc) then
      lib.init acc ++ [ (lib.removeSuffix "\\" (lib.last acc) + " " + lib.trim line) ]
    else
      acc ++ [ line ]
  ) [ ] physicalLines;
  commands = lib.filter (c: c != "" && !(lib.hasPrefix "#" c)) (map lib.trim logicalLines);

  functionNames = lib.concatMap (
    c:
    let
      m = builtins.match "([A-Za-z_][A-Za-z0-9_-]*)\\(\\) *\\{.*" c;
    in
    if m == null then [ ] else m
  ) commands;

  refsVolume =
    tainted: c:
    lib.hasInfix "/Volumes/" c
    || lib.any (v: lib.hasInfix ("$" + v) c || lib.hasInfix ("\${" + v) c) tainted;
  assignment = c: builtins.match "(export )?([A-Za-z_][A-Za-z0-9_]*)=(.*)" c;
  runsCommand = c: lib.hasInfix "$(" c || lib.hasInfix "`" c;
  isDocker = c: builtins.match "(.*/bin/)?docker(-compose)? .*" c != null;
  scriptRunsDocker = lib.any (c: lib.any isDocker (splitOperators c)) commands;
  isWaitForMount =
    c: builtins.match "until /sbin/mount \\| /usr/bin/grep -q \" on [^\"]* \\(\"; do" c != null;
  splitOperators =
    c:
    lib.foldl' (parts: sep: lib.concatMap (lib.splitString sep) parts)
      [ c ]
      [
        " || "
        " && "
        " | "
        "; "
      ];

  partAllowed =
    tainted: p:
    let
      a = assignment p;
    in
    !(refsVolume tainted p)
    || isDocker p
    || (a != null && !(runsCommand p) && (lib.head a == null || scriptRunsDocker))
    || lib.elem (lib.head (lib.splitString " " p)) ([ "echo" ] ++ functionNames);

  commandAllowed =
    tainted: c: isWaitForMount c || lib.all (p: partAllowed tainted (lib.trim p)) (splitOperators c);

  scan =
    lib.foldl'
      (
        state: c:
        let
          a = assignment c;
        in
        {
          tainted =
            state.tainted
            ++ lib.optional (a != null && !(runsCommand c) && refsVolume state.tainted c) (lib.elemAt a 1);
          found = state.found ++ lib.optional (!(commandAllowed state.tainted c)) c;
        }
      )
      {
        tainted = [ ];
        found = [ ];
      }
      commands;
in
scan.found
