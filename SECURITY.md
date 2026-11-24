# Security

Report a vulnerability through the private reporting of security advisories of this repository
on GitHub, with the pattern, the subject and the options that show it.

The library never panics on any pattern or subject. A panic,
a hang that the match, depth and heap limits do not stop, or memory use far above the heap
limit counts as a vulnerability.

A search can take time that grows exponentially with the subject, as in every backtracking
engine. That is expected behaviour, and a program that searches with patterns from outside
sets the limits of `RegexBuilder`. The match and depth limits count at each start position of a
search, so its work also grows with the length of the subject.

Fixes go to the latest release.
