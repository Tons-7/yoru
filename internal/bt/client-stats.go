package bt

type ClientStats struct {
	TorrentStats

	ActiveHalfOpenAttempts int
}

func (cl *Client) statsLocked() (stats ClientStats) {
	stats.AllConnStats = cl.connStats.Copy()
	stats.TorrentStatCounters = copyCountFields(&cl.counters)
	for t := range cl.torrents {
		stats.TorrentGauges.Add(t.gauges())
	}

	stats.ActiveHalfOpenAttempts = cl.numHalfOpen

	return
}
