# Flutter scenario checks — 27 December 2026

Test target was the working tree after the [tracker audit](2026-12-27.md).
This pass changed tests only. No session persistence or scoring changes were
applied. All inputs were offline logs or controlled fixtures.

## Repeatable checks

Run `flutter test --no-pub test/match_scenarios_test.dart` for the five new
scenarios. They cover interrupted loading, a network disconnect followed by a
game crash at all 21 pairs of boundaries in a five-event fight, cancelled
reconnects, repeated range visits and starting the tracker at each event
boundary. The full suite passed 48 tests. Flutter analysis reported no issues.

## Archive checks

| Check | Observed result |
| --- | --- |
| Production replay of 43 backups and the current log | 277 matches, 2 resumes, 415 kills, 363 downs, 72 extractions, 204 losses, 1 unknown result |
| Independent comparison using lobby IDs on entry into `eLS_Game` | All 1,333 state comparisons agreed in both the file-at-once and 10,549-part passes, including per-match counters and both streaks |
| Fresh tracker at each recognized event boundary within each file | 8,580 starts including 5,518 during play and 14 in the range. No replayed prefix notifications or unexpected suffix counts relative to uninterrupted playback |
| Raw order check | Every online level had a preceding lobby record. Both successful reconnects loaded a level. All 276 terminal EAC events arrived before the menu. No in-match video timestamp preceded its level |
| Shooting range | Four excluded downs at the range and four kills plus one down after returning to the menu |

One damaged first start record exists in Build 65, 13 Dec, 01 33 02 at
line 52228. The next valid start was 48 seconds later at line 54477.
The archive contains no video events in that interval. A synthetic kill in
the gap was missed.

## Additional probes outside the passing suite

These are synthetic inputs to investigate before changing the algorithm.
The archive did not show the corresponding counting errors. In the table,
A and B are different lobby IDs. Entering A means receiving
`OnGameStarting(A)`, `PrepareLevel 'levels/creek'`, then `MissionStarted`.

| Input sequence | Actual behavior |
| --- | --- |
| Range → menu → enter B → older range kill → live kill | Counts two kills. The same older video delivered in the menu is ignored. A video line carries no lobby ID |
| Enter A → kill → truncate file to zero → rewrite the original prefix including the kill → down | One match, two kills, one down. Temporary disappearance and restoration of the same file instead produced the correct one kill and one down |
| Prepare level → lobby A → start → kill → extraction, with no repeat of the level | Zero matches. The later lobby record clears the level |
| Enter A → empty → successful reconnect → lobby A → start → kill → extraction, without a level reload | The tracker waits for the level and misses the kill and outcome |
| Enter A → contents dumped → menu → terminal EAC | Leaves the result unknown. Moving EAC before the menu records it once |
| Complete A → complete B → replay the original A records | Three matches. The tracker only remembers the last finished lobby |
| Same-size rewrite with identical first and last 256 bytes and changed middle | Replacement goes undetected. The reader uses bounded sampling |
| Damaged video record ending in `'HUNTER_KILLED'X` | Ignored when delivered whole. Counts once if delivery stops at the quote and the invalid suffix arrives later |

For the reader, valid synthetic records passed all 844 cut positions in
an 843-byte packet, one-byte polling, 47 replacement or truncation cases
and two temporary disappearance cases. A seeded 10,116,000-byte run
delivered 180,000 lines and 144,000 recognized events. These probes
do not establish behavior during a live game or across tracker restarts
with saved state.
