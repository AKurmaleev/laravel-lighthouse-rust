SELECT json_object(
    'writers', json((SELECT json_group_array(json_array(id, name, bio)) FROM (SELECT * FROM writers ORDER BY id))),
    'profiles', json((SELECT json_group_array(json_array(id, writer_id, motto)) FROM (SELECT * FROM profiles ORDER BY id))),
    'badges', json((SELECT json_group_array(json_array(id, profile_id, label)) FROM (SELECT * FROM badges ORDER BY id))),
    'articles', json((SELECT json_group_array(json_array(id, writer_id, title, summary, status)) FROM (SELECT * FROM articles ORDER BY id))),
    'topics', json((SELECT json_group_array(json_array(id, name)) FROM (SELECT * FROM topics ORDER BY id))),
    'article_topic', json((SELECT json_group_array(json_array(article_id, topic_id, weight)) FROM (SELECT * FROM article_topic ORDER BY article_id, topic_id))),
    'images', json((SELECT json_group_array(json_array(id, url, imageable_id, imageable_type)) FROM (SELECT * FROM images ORDER BY id)))
) AS tables
