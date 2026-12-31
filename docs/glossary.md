# Glossary

## G

* **G-code**: Geometric code (ISO 6983-1) used to control the plotter.
* **G-code job**: A complete G-code file for one processed layer, including its setup, motion, parking, pauses, and footer.

## P

* **Preview preparation**: Cached bounds, path segments, and path-coverage length derived from one validated snapshot.

## Q

* **Queue entry**: One G-code source file, its validation state, and its validated snapshot in the G-code queue.

## V

* **Validated snapshot**: The canonical parsed program used by preview and plotting. It changes only through explicit reload or replacement of its queue entry.
