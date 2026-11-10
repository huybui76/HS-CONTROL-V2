; Firewall rules for the ports HS Control needs on a show machine.
;
; Windows asks the user about a listening port the first time it appears, and an operator who
; is mid-show will dismiss the dialog — which leaves the web remote and the backup silently
; unreachable until someone notices. The installer adds the rules up front, scoped to the LAN,
; and the uninstaller removes exactly those rules.
;
; The rules are per-port and named with the product, so an operator can see them in
; wf.msc and know where they came from.

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "Adding firewall rules for HS Control…"
  ; OSC out to Resolume and in from controllers.
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="HS Control OSC (7000)" dir=in action=allow protocol=UDP localport=7000 profile=domain,private'
  ; The web remote.
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="HS Control remote (4040)" dir=in action=allow protocol=TCP localport=4040 profile=domain,private'
  ; The backup/takeover beacon.
  nsExec::ExecToLog 'netsh advfirewall firewall add rule name="HS Control backup beacon (4100)" dir=in action=allow protocol=UDP localport=4100 profile=domain,private'
  Pop $0
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  DetailPrint "Removing HS Control firewall rules…"
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="HS Control OSC (7000)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="HS Control remote (4040)"'
  nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="HS Control backup beacon (4100)"'
  Pop $0
!macroend
