package tv

import (
	"testing"
	"testing/synctest"
	"time"
)

func twoEpisodes() []Item {
	return []Item{{Key: "7-1", URL: "http://pc/1", At: 60}, {Key: "7-2", URL: "http://pc/2"}}
}

func TestTheMacPlaysWhatIsAsked(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		p := playAirPlay(twoEpisodes())
		defer p.Leave()
		if first := p.Tell(Told{}); first.URL != "http://pc/1" || first.At != 60 || first.Over || p.State().Phase != Connecting {
			t.Fatalf("first answer %+v, %+v", first, p.State())
		}
		if err := p.Seek(t.Context(), 90); err == nil {
			t.Error("jumped before the episode opened")
		}
		p.Tell(Told{Key: "7-1", Phase: Playing, At: 60, Length: 1400, Volume: 0.5})
		if err := p.SetPlaying(t.Context(), false); err != nil || p.State().Phase != Paused {
			t.Errorf("paused: %v, %+v", err, p.State())
		}
		late := p.Tell(Told{Key: "7-1", Phase: Playing, At: 61, Length: 1400})
		if len(late.Orders) != 1 || late.Orders[0].What != "pause" || p.State().Phase != Paused {
			t.Errorf("an old answer undid the press: %+v, %+v", late, p.State())
		}
		if again := p.Tell(Told{Key: "7-1", Phase: Paused, At: 61, Length: 1400}); len(again.Orders) != 0 {
			t.Errorf("the press was sent twice: %+v", again)
		}
	})
}

func TestTheMacGoesOnToTheNextEpisode(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		p := playAirPlay(twoEpisodes())
		ended := Told{Key: "7-1", Phase: Ended, At: 1400, Length: 1400}
		if next := p.Tell(ended); next.Key != "7-2" || next.Over || p.State().Phase != Loading {
			t.Fatalf("after the first: %+v, %+v", next, p.State())
		}
		if p.Tell(ended); p.State().Key != "7-2" || p.State().Phase != Loading {
			t.Errorf("a late word about the first episode counted: %+v", p.State())
		}
		if last := p.Tell(Told{Key: "7-2", Phase: Ended, At: 1400, Length: 1400}); !last.Over {
			t.Errorf("after the last: %+v", last)
		}
		<-p.Done()
	})
}

func TestAClosedAppEndsAirPlay(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		p := playAirPlay(twoEpisodes())
		for range 3 {
			time.Sleep(macSilentFor - time.Second)
			p.Tell(Told{Key: "7-1", Phase: Playing, At: 60, Length: 1400})
		}
		time.Sleep(macSilentFor + time.Second)
		if p.State().Phase != Left || !p.Tell(Told{Key: "7-1", Phase: Playing}).Over {
			t.Errorf("still %+v", p.State())
		}
	})
}
