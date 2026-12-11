ZIP archives
============

The ``zemer-zip`` crate (Rust crate ``zip``) is written from PKWARE's
APPNOTE.TXT 6.3.x and RFC 1951. It lists, tests, extracts and creates archives
with stored or deflated entries, including ZIP64 sizes and offsets.

.. code-block:: console

   zemer zip list [--json] archive.zip
   zemer zip test [--json] archive.zip
   zemer zip extract [--json] [--overwrite] archive.zip output-directory
   zemer zip create [--json] [--store] [--overwrite] archive.zip file-or-directory...

``test`` decompresses every entry and checks its CRC-32 and sizes. ``extract``
rejects ``..`` components, absolute paths, names Windows cannot create, names
that collide ignoring case, and symbolic links. ``create`` deflates entries
unless ``--store`` is given. Encrypted entries, other compression methods, and
split or spanned archives are reported as unsupported.
