# Security

Report a vulnerability privately through the Security tab of this repository on GitHub. Include
the pattern, the subject and the options that reproduce it.

The library must not panic on any pattern or subject. A panic,
a hang that the match, depth and heap limits do not stop, or memory use far above the heap
limit counts as a vulnerability.

A search can take time that grows exponentially with the subject, as in every backtracking
engine. That is expected behaviour, and a program that accepts untrusted patterns
should set the limits of `RegexBuilder`. The match and depth limits count at each start position of a
search, so its work also grows with the length of the subject.

Fixes go to the latest release.
