# The text table

`core/src/text.model` is made once and then never changes: stations in the field decode with it.

    python3 crawl.py ham.stackexchange.com_en_all_2026-10 5000 http://localhost:8080      # needs a Kiwix server with the Stack Exchange ZIM files
    for s in outdoors gardening cooking mechanics diy; do python3 crawl.py $s.stackexchange.com_en_all_2026-10 700 http://localhost:8080; done
    cargo run --release -- 17 5000000                               # writes model17 = core/src/text.model

It also wants `test.txt`, your own sample messages, one a line, only to measure with. `ham.txt` is written by hand.

Trained on questions, answers and comments from Stack Exchange (Amateur Radio, The Great Outdoors, Gardening, Seasoned Advice,
Motor Vehicle Maintenance, Home Improvement), by their contributors, and on `ham.txt`.

Licence of those posts: CC BY-SA 2.5, 3.0 or 4.0, depending on the day they were written (3.0 from 2011-04-08, 4.0 from 2018-05-02).
Only 4.0 is declared compatible with GPLv3. We didn't sort the posts by date. The table holds hashes and how often one character followed others,
no text, so we don't take it for an adaptation of the posts; that is our view, not legal advice. Whoever sees it otherwise can
make a table from other text with these tools, but it wouldn't understand stations that use this one.
