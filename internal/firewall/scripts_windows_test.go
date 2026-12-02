package firewall

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"
)

const oddPath = `C:\Program Files\It's [mine]\yoru.exe`

func TestTheElevatedScriptsAreValidPowerShell(t *testing.T) {
	scripts := map[string]string{
		"allow":        allowing(4321, oddPath, false),
		"allow public": allowing(4321, oddPath, true),
		"peers":        allowingPeers(4240, oddPath),
		"status":       fmt.Sprintf(statusScript, quote("Yoru"), programFilter(oddPath)),
	}
	ctx, cancel := context.WithTimeout(t.Context(), 60*time.Second)
	defer cancel()
	for name, script := range scripts {
		parse := `$e = $null; [void][System.Management.Automation.Language.Parser]::ParseInput(` + quote(script) +
			`, [ref]$null, [ref]$e); $e | ForEach-Object { $_.Message }`
		out, err := powershell(ctx, "-EncodedCommand", encoded(parse)).Output()
		if err != nil || strings.TrimSpace(string(out)) != "" {
			t.Errorf("%s: %s %v\n%s", name, out, err, script)
		}
		if strings.Contains(script, "%!") {
			t.Errorf("%s has an unfilled placeholder: %s", name, script)
		}
	}
	if s := scripts["allow"]; !strings.Contains(s, "-Profile Private,Domain |") || !strings.Contains(s, "($false -or") {
		t.Errorf("a private-only rule reaches public networks: %s", s)
	}
	if s := scripts["allow public"]; !strings.Contains(s, "-Profile Private,Domain,Public |") || !strings.Contains(s, "($true -or") {
		t.Errorf("the public rule does not cover public networks: %s", s)
	}
}

func TestAPathWithBracketsIsMatchedExactly(t *testing.T) {
	filter := programFilter(oddPath)
	if !strings.Contains(filter, `-Program 'C:\Program Files\It''s ?mine?\yoru.exe'`) ||
		!strings.Contains(filter, `$_.Program -eq 'C:\Program Files\It''s [mine]\yoru.exe'`) {
		t.Errorf("%s", filter)
	}
}
